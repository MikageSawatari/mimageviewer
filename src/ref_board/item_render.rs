//! Board-thread-only D2D/DComp resources. Errors retain their HRESULT for the
//! host's single rebuild/terminal-failure policy; this layer never retries.
use std::collections::HashMap;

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
    geometry::{Point, Rect},
    model::{ImageHash, ItemView, NormRect},
    render_plan::{
        CropOverlayInk, CropOverlayOp, RenderPlan, SurfacePlan, SurfaceSetupOp, Transform,
        placeholder_text, render_plan,
    },
    store_worker::DecodedImage,
};

pub(crate) struct RenderScene<'a> {
    pub image_hash: ImageHash,
    pub view: &'a ItemView,
    pub preview: Option<NormRect>,
    pub border: bool,
    pub status: MaterialStatus,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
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
}

pub(crate) struct Device {
    _d3d: ID3D11Device,
    _d2d: ID2D1Device,
    context: ID2D1DeviceContext,
    composition: IDCompositionDevice,
    text: IDWriteTextFormat,
    foreground: ID2D1SolidColorBrush,
    outline: ID2D1SolidColorBrush,
    shade: ID2D1SolidColorBrush,
    bitmaps: HashMap<ImageHash, ID2D1Bitmap1>,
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
            Ok(Self {
                _d3d: d3d,
                _d2d: d2d,
                context,
                composition,
                text,
                foreground,
                outline,
                shade,
                bitmaps: HashMap::new(),
            })
        }
    }

    pub fn maximum_bitmap_size(&self) -> u32 {
        unsafe { self.context.GetMaximumBitmapSize() }
    }

    pub fn create_surface(&self, hwnd: HWND, width: u32, height: u32) -> Result<ItemSurface> {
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
            })
        }
    }

    fn new_surface(&self, plan: SurfacePlan) -> Result<IDCompositionSurface> {
        unsafe {
            self.composition.CreateSurface(
                plan.width,
                plan.height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )
        }
    }

    /// The decoded pixels are consumed, converted in place, and dropped as soon
    /// as CreateBitmap returns. Only one device bitmap remains for each hash.
    pub fn upload(&mut self, hash: ImageHash, image: DecodedImage) -> Result<()> {
        if hash != image.meta.hash || image.rgba.width() == 0 || image.rgba.height() == 0 {
            return Err(E_INVALIDARG.into());
        }
        if self.bitmaps.contains_key(&hash) {
            return Ok(());
        }
        let (width, height) = image.rgba.dimensions();
        if width.max(height) > self.maximum_bitmap_size() {
            return Err(E_INVALIDARG.into());
        }
        let pitch = width.checked_mul(4).ok_or(E_INVALIDARG)?;
        let mut pixels = image.rgba.into_raw();
        premultiply_bgra(&mut pixels);
        let bitmap = unsafe {
            self.context.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(pixels.as_ptr().cast()),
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

    pub fn draw(&mut self, item: &mut ItemSurface, scene: RenderScene<'_>) -> Result<()> {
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
        unsafe {
            let mut offset = POINT::default();
            let dxgi: IDXGISurface = item.surface.BeginDraw(None, &mut offset)?;
            // Pair DComp BeginDraw even when wrapping the atlas surface fails.
            let drawn = (|| -> Result<()> {
                let target = self.context.CreateBitmapFromDxgiSurface(
                    &dxgi,
                    Some(&bitmap_properties(
                        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    )),
                )?;
                self.context.SetTarget(&target);
                self.context.BeginDraw();
                self.draw_commands(
                    bitmap,
                    &plan,
                    scene.status,
                    scene.width,
                    scene.height,
                    scene.dpi,
                    scene.border,
                    surface_plan,
                    offset,
                );
                let result = self.context.EndDraw(None, None);
                self.context.SetTarget(None::<&ID2D1Image>);
                result
            })();
            let ended = item.surface.EndDraw();
            drawn?;
            ended?;
            item.visual.SetContent(&item.surface)?;
            item.visual.SetTransform2(&native_transform(
                surface_plan.visual_transform(),
                POINT::default(),
            ))?;
            // One opacity covers the composed image, editor and placeholder.
            // Applying it separately to overlapping primitives changes alpha.
            item.opacity.SetOpacity2(plan.opacity)?;
            self.composition.Commit()
        }
    }

    unsafe fn draw_commands(
        &self,
        bitmap: Option<&ID2D1Bitmap1>,
        plan: &RenderPlan,
        status: MaterialStatus,
        width: u32,
        height: u32,
        dpi: u32,
        border: bool,
        surface_plan: SurfacePlan,
        offset: POINT,
    ) {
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
            for op in plan.crop_overlay(dpi).into_iter().chain(
                crate::ref_board::render_plan::border_overlay(width, height, dpi, border),
            ) {
                let brush = |ink| match ink {
                    CropOverlayInk::Shade => &self.shade,
                    CropOverlayInk::Outline => &self.outline,
                    CropOverlayInk::Foreground => &self.foreground,
                };
                match op {
                    CropOverlayOp::Fill { rect, ink } => {
                        self.context.FillRectangle(&native_rect(rect), brush(ink));
                    }
                    CropOverlayOp::Stroke { rect, ink, width } => {
                        self.context.DrawRectangle(
                            &native_rect(rect),
                            brush(ink),
                            width as f32,
                            None,
                        );
                    }
                }
            }
            self.context.PopAxisAlignedClip();
        }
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

fn premultiply_bgra(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        let [r, g, b, a] = [pixel[0], pixel[1], pixel[2], pixel[3]];
        let premultiply = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        pixel.copy_from_slice(&[premultiply(b), premultiply(g), premultiply(r), a]);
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
    fn upload_conversion_premultiplies_alpha_and_swaps_only_color_axes() {
        let mut pixels = [255, 100, 40, 128, 9, 8, 7, 0, 3, 2, 1, 255];
        premultiply_bgra(&mut pixels);
        assert_eq!(pixels, [20, 50, 128, 128, 0, 0, 0, 0, 1, 2, 3, 255]);
    }

    #[test]
    fn renderer_classifies_device_loss_without_classifying_argument_errors() {
        assert!(is_device_lost(&D2DERR_RECREATE_TARGET.into()));
        assert!(is_device_lost(&DXGI_ERROR_DEVICE_REMOVED.into()));
        assert!(!is_device_lost(&E_INVALIDARG.into()));
    }
}

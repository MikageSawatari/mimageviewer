use super::*;
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    Direct3D::D3D_DRIVER_TYPE_HARDWARE,
    Direct3D11::*,
    DirectComposition::*,
    Dxgi::{Common::*, IDXGIDevice, IDXGISurface},
};
use windows::core::Interface;

pub(super) const WIDTH: i32 = 400;
pub(super) const HEIGHT: i32 = 300;

// Premultiplied BGRA: solid left edge, translucent gradient, alpha-zero round hole.
fn pixels(width: i32, height: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let u = x as f32 / width as f32;
            let v = y as f32 / height as f32;
            let hole = (u - 0.5).powi(2) + ((v - 0.5) * 0.75).powi(2) < 0.09_f32.powi(2);
            let a = if hole {
                0
            } else if u < 0.15 {
                255
            } else {
                (240.0 - 190.0 * u) as u8
            };
            for c in [80, (80.0 + v * 175.0) as u8, (255.0 - u * 90.0) as u8] {
                out.push((c as u16 * a as u16 / 255) as u8);
            }
            out.push(a);
        }
    }
    out
}

pub(super) enum Renderer {
    Layered {
        source: Vec<u8>,
    },
    Dcomp {
        device: IDCompositionDevice,
        _target: IDCompositionTarget,
        visual: IDCompositionVisual,
        factory: ID2D1Factory,
        source: Vec<u8>,
    },
}

impl Renderer {
    pub(super) unsafe fn new(hwnd: HWND, mode: Mode) -> windows::core::Result<Self> {
        unsafe {
            if mode == Mode::Layered {
                return Ok(Self::Layered {
                    source: pixels(WIDTH, HEIGHT),
                });
            }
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
            let dxgi: IDXGIDevice = d3d.ok_or(E_FAIL)?.cast()?;
            let device: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let visual = device.CreateVisual()?;
            target.SetRoot(&visual)?;
            let factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            Ok(Self::Dcomp {
                device,
                _target: target,
                visual,
                factory,
                source: pixels(WIDTH, HEIGHT),
            })
        }
    }

    pub(super) unsafe fn draw(
        &self,
        hwnd: HWND,
        opacity: u8,
        log: &Trace,
    ) -> windows::core::Result<()> {
        unsafe {
            let mut rect = RECT::default();
            GetWindowRect(hwnd, &mut rect)?;
            let width = (rect.right - rect.left).max(1);
            let height = (rect.bottom - rect.top).max(1);
            let started = Instant::now();
            match self {
                Self::Layered { source } => {
                    // This is deliberately the CPU-resampling candidate from §5.5(a).
                    let mut data = vec![0u8; (width * height * 4) as usize];
                    for y in 0..height {
                        let sy = ((y as f32 + 0.5) * HEIGHT as f32 / height as f32 - 0.5)
                            .clamp(0.0, (HEIGHT - 1) as f32);
                        let y0 = sy.floor() as i32;
                        let y1 = (y0 + 1).min(HEIGHT - 1);
                        let fy = sy - y0 as f32;
                        for x in 0..width {
                            let sx = ((x as f32 + 0.5) * WIDTH as f32 / width as f32 - 0.5)
                                .clamp(0.0, (WIDTH - 1) as f32);
                            let x0 = sx.floor() as i32;
                            let x1 = (x0 + 1).min(WIDTH - 1);
                            let fx = sx - x0 as f32;
                            for c in 0..4 {
                                let at = |x, y| source[((y * WIDTH + x) * 4 + c) as usize] as f32;
                                let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
                                let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
                                data[((y * width + x) * 4 + c) as usize] =
                                    (top * (1.0 - fy) + bottom * fy).round() as u8;
                            }
                        }
                    }
                    let dc = CreateCompatibleDC(None);
                    if dc.is_invalid() {
                        return Err(windows::core::Error::from_win32());
                    }
                    let info = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: width,
                            biHeight: -height,
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let mut bits = std::ptr::null_mut();
                    let bitmap =
                        match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                        {
                            Ok(bitmap) => bitmap,
                            Err(e) => {
                                let _ = DeleteDC(dc);
                                return Err(e);
                            }
                        };
                    let old = SelectObject(dc, bitmap.into());
                    std::ptr::copy_nonoverlapping(data.as_ptr(), bits.cast(), data.len());
                    let result = UpdateLayeredWindow(
                        hwnd,
                        None,
                        Some(&POINT {
                            x: rect.left,
                            y: rect.top,
                        }),
                        Some(&SIZE {
                            cx: width,
                            cy: height,
                        }),
                        Some(dc),
                        Some(&POINT::default()),
                        COLORREF(0),
                        Some(&BLENDFUNCTION {
                            BlendOp: AC_SRC_OVER as u8,
                            BlendFlags: 0,
                            SourceConstantAlpha: opacity,
                            AlphaFormat: AC_SRC_ALPHA as u8,
                        }),
                        ULW_ALPHA,
                    );
                    SelectObject(dc, old);
                    let _ = DeleteObject(bitmap.into());
                    let _ = DeleteDC(dc);
                    result?;
                }
                Self::Dcomp {
                    device,
                    visual,
                    factory,
                    source,
                    ..
                } => {
                    let surface = device.CreateSurface(
                        width as u32,
                        height as u32,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_ALPHA_MODE_PREMULTIPLIED,
                    )?;
                    let mut offset = POINT::default();
                    let dxgi: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
                    // Every successful BeginDraw is paired even if a later API fails.
                    let drawn = (|| -> windows::core::Result<()> {
                        let format = D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        };
                        let rt = factory.CreateDxgiSurfaceRenderTarget(
                            &dxgi,
                            &D2D1_RENDER_TARGET_PROPERTIES {
                                pixelFormat: format,
                                dpiX: 96.0,
                                dpiY: 96.0,
                                ..Default::default()
                            },
                        )?;
                        log.event(
                            "d2d_limits",
                            format!(
                                "hwnd={} maximum_bitmap_size={}",
                                handle(hwnd),
                                rt.GetMaximumBitmapSize()
                            ),
                        );
                        let bitmap = rt.CreateBitmap(
                            D2D_SIZE_U {
                                width: WIDTH as u32,
                                height: HEIGHT as u32,
                            },
                            Some(source.as_ptr().cast()),
                            (WIDTH * 4) as u32,
                            &D2D1_BITMAP_PROPERTIES {
                                pixelFormat: format,
                                dpiX: 96.0,
                                dpiY: 96.0,
                            },
                        )?;
                        rt.BeginDraw();
                        let destination = D2D_RECT_F {
                            left: offset.x as f32,
                            top: offset.y as f32,
                            right: (offset.x + width) as f32,
                            bottom: (offset.y + height) as f32,
                        };
                        rt.PushAxisAlignedClip(&destination, D2D1_ANTIALIAS_MODE_ALIASED);
                        rt.Clear(Some(&D2D1_COLOR_F::default()));
                        // DComp's atlas offset is in physical pixels; the target uses 96 DPI.
                        rt.DrawBitmap(
                            &bitmap,
                            Some(&destination),
                            opacity as f32 / 255.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                        rt.PopAxisAlignedClip();
                        rt.EndDraw(None, None)
                    })();
                    let ended = surface.EndDraw();
                    drawn?;
                    ended?;
                    visual.SetContent(&surface)?;
                    device.Commit()?;
                }
            }
            log.event(
                "render_submitted",
                format!(
                    "hwnd={} size={}x{} opacity={} elapsed_us={} pixel_visibility=unmeasured",
                    handle(hwnd),
                    width,
                    height,
                    opacity,
                    started.elapsed().as_micros()
                ),
            );
            Ok(())
        }
    }
}

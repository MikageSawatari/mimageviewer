//! Last display-only D3D11 pass; never participates in video scale preparation.
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

const VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/video_cvd_vs_main.cso"));
const PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/video_cvd_ps_main.cso"));

#[repr(C)]
#[derive(Clone, Copy)]
struct Constants {
    rows: [[f32; 4]; 7],
}

#[cfg(test)]
pub(super) mod gpu_tests {
    use super::*;
    use crate::cvd_sim::{CvdSimKind, simulate_background_srgb8, transform};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use windows::core::Interface;

    pub(in super::super) fn device() -> (ID3D11Device1, ID3D11DeviceContext) {
        crate::test_gpu_group::assert_gpu_test_group();
        let mut base: Option<ID3D11Device> = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG::default(),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut base),
                None,
                Some(&mut context),
            )
            .expect("create CVD WARP device");
        }
        (
            base.expect("device").cast().expect("ID3D11Device1"),
            context.expect("context"),
        )
    }

    fn texture(device: &ID3D11Device1, width: u32, staging: bool) -> ID3D11Texture2D {
        let mut texture = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if staging {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: if staging {
                0
            } else {
                D3D11_BIND_RENDER_TARGET.0 as u32
            },
            CPUAccessFlags: if staging {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            ..Default::default()
        };
        unsafe {
            device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .expect("CVD test texture");
        }
        texture.expect("CVD test texture value")
    }

    #[test]
    fn native_cvd_hlsl_matches_opaque_cpu_all_models_severities_and_ignored_alpha() {
        let (device, context) = device();
        // Video is opaque (DXGI_ALPHA_MODE_IGNORE), including alpha-zero RGB
        // and RGB > alpha. Identical RGB with different alpha must match.
        // Also cover both tritan half-planes and boundary grey.
        let pixels: [[u8; 4]; 20] = [
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [91, 91, 91, 255],
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [230, 20, 72, 255],
            [12, 199, 211, 255],
            [30, 70, 90, 128],
            [128, 0, 0, 128],
            [0, 0, 128, 128],
            [200, 40, 12, 128],
            [99, 11, 54, 0],
            [0, 122, 255, 0],
            [0, 0, 0, 0],
            [255, 255, 255, 1],
            [200, 40, 12, 255],
            [200, 40, 12, 64],
            [200, 40, 12, 1],
            [200, 40, 12, 0],
        ];
        let width = pixels.len() as u32;
        let bgra: Vec<u8> = pixels
            .iter()
            .flat_map(|p| [p[2], p[1], p[0], p[3]])
            .collect();
        let mut pipeline = VideoCvdPipeline::new(&device).expect("CVD pipeline");
        let source = pipeline
            .target(&device, width, 1)
            .expect("CVD intermediate");
        let target = texture(&device, width, false);
        let staging = texture(&device, width, true);
        unsafe {
            context.UpdateSubresource(&source, 0, None, bgra.as_ptr().cast(), width * 4, 0);
        }
        for kind in [
            CvdSimKind::Protan,
            CvdSimKind::Deutan,
            CvdSimKind::Tritan,
            CvdSimKind::Achromat,
        ] {
            for severity in (10..=100).step_by(10) {
                let transform = transform(kind, severity);
                pipeline
                    .draw(&device, &context, &target, transform)
                    .expect("draw CVD");
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                let actual: Vec<[u8; 4]> = unsafe {
                    context.CopyResource(&staging, &target);
                    context
                        .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                        .expect("map CVD result");
                    let row =
                        std::slice::from_raw_parts(mapped.pData.cast::<u8>(), width as usize * 4);
                    let result = row
                        .chunks_exact(4)
                        .map(|p| [p[2], p[1], p[0], p[3]])
                        .collect();
                    context.Unmap(&staging, 0);
                    result
                };
                for (index, (pixel, actual)) in pixels.iter().zip(actual).enumerate() {
                    let expected =
                        simulate_background_srgb8([pixel[0], pixel[1], pixel[2]], transform);
                    assert_eq!(actual[3], 255, "video output alpha is always opaque");
                    for channel in 0..3 {
                        assert!(
                            actual[channel].abs_diff(expected[channel]) <= 1,
                            "{kind:?} {severity}% pixel {index} channel {channel}: actual={actual:?}, expected={expected:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn native_cvd_intermediate_reuses_equal_size_and_replaces_resized_target() {
        let (device, _) = device();
        let mut pipeline = VideoCvdPipeline::new(&device).expect("CVD pipeline");
        assert!(pipeline.intermediate.is_none());
        let first = pipeline.target(&device, 17, 11).expect("first target");
        let same = pipeline.target(&device, 17, 11).expect("same target");
        assert_eq!(first.as_raw(), same.as_raw());
        let resized = pipeline.target(&device, 21, 12).expect("resized target");
        assert_ne!(first.as_raw(), resized.as_raw());
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            resized.GetDesc(&mut desc);
        }
        assert_eq!((desc.Width, desc.Height), (21, 12));
        assert_eq!(desc.Format, DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(
            desc.BindFlags,
            (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32
        );
    }
}

impl From<egui_wgpu::DisplayColorTransform> for Constants {
    fn from(t: egui_wgpu::DisplayColorTransform) -> Self {
        let mut rows = [[0.0; 4]; 7];
        for (dst, src) in rows
            .iter_mut()
            .zip(t.m1.iter().chain(t.m2.iter()).chain(std::iter::once(&t.n)))
        {
            dst[..3].copy_from_slice(src);
        }
        Self { rows }
    }
}

pub(super) struct VideoCvdPipeline {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    constants: ID3D11Buffer,
    intermediate: Option<(u32, u32, ID3D11Texture2D, ID3D11ShaderResourceView)>,
}

impl VideoCvdPipeline {
    pub(super) fn new(device: &ID3D11Device1) -> Result<Self, String> {
        let (mut vertex, mut pixel, mut constants) = (None, None, None);
        unsafe {
            device
                .CreateVertexShader(VS, None, Some(&mut vertex))
                .map_err(|e| format!("CVD vertex shader: {e:?}"))?;
            device
                .CreatePixelShader(PS, None, Some(&mut pixel))
                .map_err(|e| format!("CVD pixel shader: {e:?}"))?;
            device
                .CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: std::mem::size_of::<Constants>() as u32,
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut constants),
                )
                .map_err(|e| format!("CVD constants: {e:?}"))?;
        }
        Ok(Self {
            vertex: vertex.ok_or("CVD vertex shader was null")?,
            pixel: pixel.ok_or("CVD pixel shader was null")?,
            constants: constants.ok_or("CVD constants were null")?,
            intermediate: None,
        })
    }

    pub(super) fn target(
        &mut self,
        device: &ID3D11Device1,
        width: u32,
        height: u32,
    ) -> Result<ID3D11Texture2D, String> {
        if self
            .intermediate
            .as_ref()
            .is_none_or(|(w, h, _, _)| (*w, *h) != (width, height))
        {
            let mut texture = None;
            let mut view = None;
            unsafe {
                device
                    .CreateTexture2D(
                        &D3D11_TEXTURE2D_DESC {
                            Width: width,
                            Height: height,
                            MipLevels: 1,
                            ArraySize: 1,
                            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                                Count: 1,
                                Quality: 0,
                            },
                            Usage: D3D11_USAGE_DEFAULT,
                            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0)
                                as u32,
                            ..Default::default()
                        },
                        None,
                        Some(&mut texture),
                    )
                    .map_err(|e| format!("CVD intermediate: {e:?}"))?;
            }
            let texture = texture.ok_or("CVD intermediate was null")?;
            unsafe {
                device
                    .CreateShaderResourceView(&texture, None, Some(&mut view))
                    .map_err(|e| format!("CVD source view: {e:?}"))?;
            }
            self.intermediate = Some((
                width,
                height,
                texture,
                view.ok_or("CVD source view was null")?,
            ));
            crate::perf::event(
                "video_cvd",
                "intermediate",
                None,
                0,
                &[
                    ("width", serde_json::Value::from(width)),
                    ("height", serde_json::Value::from(height)),
                    ("count", serde_json::Value::from(1)),
                    (
                        "bytes",
                        serde_json::Value::from(u64::from(width) * u64::from(height) * 4),
                    ),
                ],
            );
        }
        Ok(self.intermediate.as_ref().expect("created above").2.clone())
    }

    pub(super) fn draw(
        &self,
        device: &ID3D11Device1,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        transform: egui_wgpu::DisplayColorTransform,
    ) -> Result<(), String> {
        let (width, height, _, source) = self
            .intermediate
            .as_ref()
            .ok_or("CVD intermediate is missing")?;
        let mut view = None;
        let constants = Constants::from(transform);
        unsafe {
            device
                .CreateRenderTargetView(target, None, Some(&mut view))
                .map_err(|e| format!("CVD target view: {e:?}"))?;
            let view = view.ok_or("CVD target view was null")?;
            context.UpdateSubresource(
                &self.constants,
                0,
                None,
                (&constants as *const Constants).cast(),
                0,
                0,
            );
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vertex, None);
            context.PSSetShader(&self.pixel, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.PSSetShaderResources(0, Some(&[Some(source.clone())]));
            context.RSSetState(None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: *width as f32,
                Height: *height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            context.OMSetBlendState(None, None, u32::MAX);
            context.OMSetDepthStencilState(None, 0);
            context.OMSetRenderTargets(Some(&[Some(view)]), None);
            context.Draw(3, 0);
            context.PSSetShaderResources(0, Some(&[None]));
            context.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}

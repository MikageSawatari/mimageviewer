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

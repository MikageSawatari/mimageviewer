//! Immutable per-material color, per-callback uniforms, and the shared screen/export shader.
use crate::displayed_image_transform::DisplayedImageTransform;
use crate::plane_view::{PlaneLensKind, PlaneTilt, PlaneViewAnchor};
use egui::{Rect, Vec2};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

mod export;
#[cfg(test)]
mod gpu_tests;
pub(crate) use export::{PlaneFrameRenderer, PlaneOutputChoice, resolve_plane_output_size};

pub(crate) const PLANE_SHADER: &str = r#"
struct Vertex { @builtin(position) position:vec4<f32> };
@vertex fn vs_main(@builtin(vertex_index) i:u32)->Vertex {
    var p=array<vec2<f32>,3>(vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.));
    var o:Vertex; o.position=vec4(p[i],0.,1.); return o;
}
struct Params {
    canvas:vec4<f32>, lens:vec4<f32>, camera:vec4<f32>, paint:vec4<f32>, frame:vec4<f32>,
    crop:vec4<f32>, coverage:vec4<f32>, material:vec4<f32>, mapping:vec4<f32>,
    underlay:vec4<f32>, checker:vec4<f32>, background:vec4<f32>, view:vec4<f32>,
    board_x:vec4<f32>, board_y:vec4<f32>, board_z:vec4<f32>,
    paint2:vec4<f32>, frame2:vec4<f32>, crop2:vec4<f32>, coverage2:vec4<f32>,
    material2:vec4<f32>, underlay2:vec4<f32>, checker2:vec4<f32>, view2:vec4<f32>,
    slots:vec4<f32>, white:vec4<f32>,
};
@group(0) @binding(0) var color:texture_2d<f32>;
@group(0) @binding(1) var samp:sampler;
@group(0) @binding(2) var color2:texture_2d<f32>;
@group(1) @binding(0) var<uniform> params:Params;
fn inside(p:vec2<f32>, lo:vec2<f32>, hi:vec2<f32>)->bool { return all(p>=lo) && all(p<=hi); }
fn rotate_uv(p:vec2<f32>, rotation:f32)->vec2<f32> {
    let q=u32(rotation+0.5)%4u;
    if q==1u {return vec2(p.y,1.-p.x);}
    if q==2u {return vec2(1.-p.x,1.-p.y);}
    if q==3u {return vec2(1.-p.y,p.x);}
    return p;
}
fn page_point(q:vec2<f32>, paint:vec4<f32>, frame:vec4<f32>, crop:vec4<f32>,
              coverage:vec4<f32>, material:vec4<f32>, view:vec4<f32>)->vec3<f32> {
    let delta=q-frame.xy;
    let local=vec2(frame.z*delta.x+frame.w*delta.y,-frame.w*delta.x+frame.z*delta.y);
    let in_uv=(frame.xy+local-paint.xy)/paint.zw;
    let source_uv=mix(crop.xy,crop.zw,rotate_uv(in_uv,view.x));
    let tex_uv=(source_uv-material.xy)/material.zw;
    let valid=inside(in_uv,vec2(0.),vec2(1.)) && inside(source_uv,coverage.xy,coverage.zw)
        && inside(tex_uv,vec2(0.),vec2(1.));
    return vec3(tex_uv,select(0.,1.,valid));
}
@fragment fn fs_main(in:Vertex)->@location(0) vec4<f32> {
    let p=params.mapping.xy+in.position.xy*params.mapping.zw;
    let c=params.canvas.xy+params.lens.xy*params.canvas.zw;
    let radius=0.5*min(params.canvas.z,params.canvas.w);
    let u=(p-c)/radius; let r=length(u); let k=params.camera.x;
    let kr=k*r;
    // Equisolid has an algebraic inverse before projection. Use it for spreads and
    // the existing tilted path; retain the exact single-page identity arithmetic.
    let stable_equisolid=params.lens.w>1.5 && (params.camera.z<0.5 || params.slots.x>0.5);
    var theta=kr; var valid=true;
    if params.lens.w>0.5 && params.lens.w<1.5 { theta=2.*atan(0.5*kr); }
    if params.lens.w>1.5 {
        valid=kr<=2.;
        if !stable_equisolid { theta=2.*asin(clamp(0.5*kr,0.,1.)); }
    } else { valid=theta<3.141592653589793; }
    theta=select(0.,theta,valid);
    var sigma=select(sin(theta)/max(r,1.e-6),k,r<1.e-6);
    var cosine=cos(theta);
    if stable_equisolid {
        // sin(2 asin(x))=2*x*sqrt(1-x*x), cos(2 asin(x))=1-2*x*x.
        // The inverse-trig round trip can move a spread sample across a paint edge;
        // before perspective its independent approximations are magnified as well.
        let safe_kr=select(0.,kr,valid); let squared=safe_kr*safe_kr;
        let sine=safe_kr*sqrt(max(1.-0.25*squared,0.));
        sigma=select(sine/max(r,1.e-6),k,r<1.e-6);
        cosine=1.-0.5*squared;
    }
    let d=vec3(sigma*u,cosine);
    // Stage one retains the untilted revision-1/2 arithmetic and its k~=0 identity path.
    let den=d.z; valid=valid && den>1.e-6;
    let t=1./max(den,1.e-6);
    let v=max(t,0.)*d-vec3(0.,0.,1.);
    var offset=(radius/max(k,1.e-7))*v.xy;
    var q=c+offset;
    if k<=1.e-7 {offset=p-c; q=p;}
    // Stage two is a fixed 50-degree diagonal pinhole camera. Exact I skips all extra
    // arithmetic; the 0.01-degree release tolerance must not erase tiny live rotations.
    if params.camera.z<0.5 {
        let nx=params.board_x.xyz; let ny=params.board_y.xyz; let n=params.board_z.xyz;
        let focal=params.camera.y; let ray=vec3(offset,focal);
        let board_den=dot(n,ray); let epsilon=1.e-6*length(ray);
        let safe_den=select(1.,-1.,board_den<0.)*max(abs(board_den),epsilon);
        let raw_t=n.z*focal/safe_den;
        valid=valid && abs(n.z)>1.e-6 && abs(board_den)>epsilon && raw_t>0.;
        let board_t=select(1.,raw_t,valid);
        let board_v=board_t*ray-vec3(0.,0.,focal);
        q=c+vec2(dot(nx,board_v),dot(ny,board_v));
    }
    let first=page_point(q,params.paint,params.frame,params.crop,params.coverage,params.material,params.view);
    let second=page_point(q,params.paint2,params.frame2,params.crop2,params.coverage2,params.material2,params.view2);
    // Every lane computes each slot's own gradients before ownership is selected.
    // Selecting UV first would create a false derivative across the spine's 2x2 quad.
    let dx=dpdx(first.xy); let dy=dpdy(first.xy);
    let dx2=dpdx(second.xy); let dy2=dpdy(second.xy);
    let spread=params.slots.x>0.5;
    let owns_first=!spread || q.x<params.slots.y;
    let owns_second=spread && q.x>=params.slots.y;
    var sample_color=vec4(0.); var underlay=params.underlay; var checker=params.checker;
    var page_valid=false;
    if valid && owns_first && first.z>0.5 {
        sample_color=textureSampleGrad(color,samp,first.xy,dx,dy);
        page_valid=true;
    } else if valid && owns_second && second.z>0.5 {
        sample_color=textureSampleGrad(color2,samp,second.xy,dx2,dy2);
        underlay=params.underlay2; checker=params.checker2;
        page_valid=true;
    }
    let check=floor((p-checker.xy)/checker.zw);
    let odd=((check.x+check.y)%2.+2.)%2.;
    let gray=select(224./255.,176./255.,odd>=1.);
    let under=select(underlay.xyz,vec3(gray),underlay.w>0.5);
    let pixel=vec4(sample_color.rgb+under*(1.-sample_color.a),1.);
    let outside=select(vec4(0.),vec4(params.background.xyz,1.),params.camera.w>0.5);
    let white_valid=valid && params.slots.z>0.5 && inside(q,params.white.xy,params.white.zw);
    // The real page owns overlaps with its unrotated white companion.
    return select(select(outside,vec4(1.),white_valid),pixel,page_valid);
}
"#;

// Count allocation lifetime, including requests surviving the interactive state.
static LIVE_COLOR_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) fn resident_bytes() -> u64 {
    LIVE_COLOR_BYTES.load(Ordering::Relaxed)
}
struct PlaneAllocation(u64);
impl PlaneAllocation {
    fn new(bytes: u64) -> Self {
        LIVE_COLOR_BYTES.fetch_add(bytes, Ordering::Relaxed);
        Self(bytes)
    }
}
impl Drop for PlaneAllocation {
    fn drop(&mut self) {
        LIVE_COLOR_BYTES.fetch_sub(self.0, Ordering::Relaxed);
    }
}

pub(crate) struct PlaneGpuResources {
    // Explicitly retain the copied texture for the material allocation lifetime.
    pub _color: crate::gpu_color_copy::MipColor,
    pub sampler: wgpu::Sampler,
}
pub(crate) struct PlaneGpuCopy {
    pub texture_id: egui::TextureId,
    pub gpu: PlaneGpuResources,
    _allocation: PlaneAllocation,
}
pub(crate) struct PlaneMaterial {
    pub copy: Arc<PlaneGpuCopy>,
    pub description: PlaneMaterialDescription,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlaneMaterialDescription {
    pub source_size: [usize; 2],
    pub texture_size: Vec2,
    pub coverage: Rect,
    pub sampler_roi: Rect,
    pub display_basis: crate::material_display_basis::MaterialDisplayBasis,
    pub material_kind: crate::gpu_lanczos::FullscreenPageMaterialKind,
}
impl PlaneMaterial {
    pub(crate) fn with_description(
        copy: Arc<PlaneGpuCopy>,
        description: PlaneMaterialDescription,
    ) -> Arc<Self> {
        Arc::new(Self { copy, description })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaneRenderParams {
    pub values: [[f32; 4]; 26],
}
impl PlaneRenderParams {
    #[cfg(test)]
    pub(crate) fn screen(
        transform: &DisplayedImageTransform,
        canvas: Rect,
        center: Vec2,
        strength: f32,
        lens: PlaneLensKind,
        tilt: PlaneTilt,
        material: PlaneMaterialDescription,
        underlay: &crate::ui_fullscreen::FsBgStyle,
        background: egui::Color32,
    ) -> Self {
        Self::screen_with_fill_mode(
            transform,
            canvas,
            center,
            strength,
            lens,
            tilt,
            material,
            underlay,
            background,
            crate::plane_view::PlaneFillMode::Auto,
        )
        .0
    }

    pub(crate) fn screen_with_fill_mode(
        transform: &DisplayedImageTransform,
        canvas: Rect,
        center: Vec2,
        strength: f32,
        lens: PlaneLensKind,
        tilt: PlaneTilt,
        material: PlaneMaterialDescription,
        underlay: &crate::ui_fullscreen::FsBgStyle,
        background: egui::Color32,
        fill_mode: crate::plane_view::PlaneFillMode,
    ) -> (Self, f32) {
        let ppp = transform.pixels_per_point;
        let paint = transform.paint_rect * ppp;
        let frame = transform.full_image_rect.center() * ppp;
        let (sin, cos) = transform.free_rotation_rad.sin_cos();
        let coverage = material.coverage;
        let roi = material.sampler_roi;
        let source = Rect::from_min_max(
            coverage.min + coverage.size() * roi.min.to_vec2(),
            coverage.min + coverage.size() * roi.max.to_vec2(),
        );
        let (rgb, kind, cell) = match underlay {
            crate::ui_fullscreen::FsBgStyle::Solid(color) => {
                (color.to_array(), 0., Vec2::splat(1.))
            }
            crate::ui_fullscreen::FsBgStyle::Checker(texture) => (
                [0; 4],
                1.,
                Vec2::new(
                    texture.resolution()[0] as f32,
                    texture.resolution()[1] as f32,
                ) * ppp
                    * 0.5,
            ),
        };
        let crop = transform.uv_rect;
        let canvas = canvas * ppp;
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        let quad = match fill_mode {
            crate::plane_view::PlaneFillMode::Auto => {
                crate::plane_view::plane_effective_quad(transform, material)
                    .map(|q| q.map(|p| p * ppp))
            }
            crate::plane_view::PlaneFillMode::Locked(_) => None,
        };
        let k_fill = crate::plane_view::plane_fill_for_mode(
            canvas,
            canvas.min + center * canvas.size(),
            quad,
            lens,
            fill_mode,
        );
        if let Some(started) = started {
            crate::perf::event(
                "plane_view",
                "fill_coefficient",
                None,
                0,
                &[("ms", (started.elapsed().as_secs_f64() * 1000.).into())],
            );
        }
        let bg = background.to_array();
        let [nx, ny, n] = tilt.matrix();
        (
            Self {
                values: [
                    [canvas.min.x, canvas.min.y, canvas.width(), canvas.height()],
                    [center.x, center.y, strength, lens.shader_id()],
                    [
                        strength * k_fill,
                        crate::plane_view::plane_perspective_focal_length(canvas),
                        if tilt.is_exact_identity() { 1. } else { 0. },
                        0.,
                    ],
                    [paint.min.x, paint.min.y, paint.width(), paint.height()],
                    [frame.x, frame.y, cos, sin],
                    [crop.min.x, crop.min.y, crop.max.x, crop.max.y],
                    [
                        coverage.min.x,
                        coverage.min.y,
                        coverage.max.x,
                        coverage.max.y,
                    ],
                    [source.min.x, source.min.y, source.width(), source.height()],
                    [0., 0., 1., 1.],
                    [
                        rgb[0] as f32 / 255.,
                        rgb[1] as f32 / 255.,
                        rgb[2] as f32 / 255.,
                        kind,
                    ],
                    [paint.min.x, paint.min.y, cell.x, cell.y],
                    [
                        bg[0] as f32 / 255.,
                        bg[1] as f32 / 255.,
                        bg[2] as f32 / 255.,
                        1.,
                    ],
                    [transform.rotation.degrees() as f32 / 90., 0., 0., 0.],
                    [nx[0], nx[1], nx[2], 0.],
                    [ny[0], ny[1], ny[2], 0.],
                    [n[0], n[1], n[2], 0.],
                    // Inactive slot still has finite UVs and derivatives.
                    [paint.min.x, paint.min.y, paint.width(), paint.height()],
                    [frame.x, frame.y, cos, sin],
                    [crop.min.x, crop.min.y, crop.max.x, crop.max.y],
                    [
                        coverage.min.x,
                        coverage.min.y,
                        coverage.max.x,
                        coverage.max.y,
                    ],
                    [source.min.x, source.min.y, source.width(), source.height()],
                    [
                        rgb[0] as f32 / 255.,
                        rgb[1] as f32 / 255.,
                        rgb[2] as f32 / 255.,
                        kind,
                    ],
                    [paint.min.x, paint.min.y, cell.x, cell.y],
                    [transform.rotation.degrees() as f32 / 90., 0., 0., 0.],
                    [0.; 4],
                    [0.; 4],
                ],
            },
            k_fill,
        )
    }
    /// Add the right page; camera/tilt/canvas remain shared with the left page.
    pub(crate) fn with_second_page(mut self, right: &Self, spine_left_physical_x: f32) -> Self {
        for (dst, src) in [
            (16, 3),
            (17, 4),
            (18, 5),
            (19, 6),
            (20, 7),
            (21, 9),
            (22, 10),
            (23, 12),
        ] {
            self.values[dst] = right.values[src];
        }
        self.values[24][0] = 1.;
        self.values[24][1] = spine_left_physical_x;
        self
    }
    pub(crate) fn with_white_companion(mut self, rect_physical: Rect) -> Self {
        self.values[24][2] = 1.;
        self.values[25] = [
            rect_physical.min.x,
            rect_physical.min.y,
            rect_physical.max.x,
            rect_physical.max.y,
        ];
        self
    }
    pub(crate) fn with_effective_quad(
        mut self,
        quad_physical: Option<[egui::Pos2; 4]>,
        fill_mode: crate::plane_view::PlaneFillMode,
    ) -> (Self, f32) {
        let lens = match self.values[1][3] as u32 {
            1 => PlaneLensKind::Stereographic,
            2 => PlaneLensKind::EquisolidAngle,
            _ => PlaneLensKind::Equidistant,
        };
        let canvas = self.canvas();
        let center = egui::vec2(self.values[1][0], self.values[1][1]);
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        let k_fill = crate::plane_view::plane_fill_for_mode(
            canvas,
            canvas.min + center * canvas.size(),
            quad_physical,
            lens,
            fill_mode,
        );
        if let Some(started) = started {
            crate::perf::event(
                "plane_view",
                "fill_coefficient",
                None,
                0,
                &[("ms", (started.elapsed().as_secs_f64() * 1000.).into())],
            );
        }
        self.values[2][0] = self.values[1][2] * k_fill;
        (self, k_fill)
    }
    fn bytes(&self) -> Vec<u8> {
        self.values
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }
    pub(crate) fn canvas(&self) -> Rect {
        let v = self.values[0];
        Rect::from_min_size(egui::pos2(v[0], v[1]), egui::vec2(v[2], v[3]))
    }
    pub(crate) fn for_output(mut self, size: [u32; 2]) -> Self {
        let c = self.canvas();
        self.values[8] = [
            c.min.x,
            c.min.y,
            c.width() / size[0] as f32,
            c.height() / size[1] as f32,
        ];
        self.values[2][3] = 1.;
        self
    }
}
pub(crate) struct PlaneFrameSnapshot {
    pub context: crate::app::ViewerContextId,
    pub anchor: PlaneViewAnchor,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retains the first material and its GPU allocation for the immutable frame snapshot lifetime"
        )
    )]
    pub material: Arc<PlaneMaterial>,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retains the second spread material and its GPU allocation until the immutable frame snapshot is dropped"
        )
    )]
    pub second_material: Option<Arc<PlaneMaterial>>,
    pub material_bind: wgpu::BindGroup,
    pub params: PlaneRenderParams,
    /// Actual pre-strength coefficient used for this frame, including its 80° bound.
    pub k_fill: f32,
}
impl PlaneFrameSnapshot {
    pub(crate) fn new(
        device: &wgpu::Device,
        pipeline: &PlanePipeline,
        context: crate::app::ViewerContextId,
        anchor: PlaneViewAnchor,
        material: Arc<PlaneMaterial>,
        second_material: Option<Arc<PlaneMaterial>>,
        params: PlaneRenderParams,
        k_fill: f32,
    ) -> Self {
        let second = second_material.as_ref().unwrap_or(&material);
        let material_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plane immutable slot pair"),
            layout: &pipeline.material_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&material.copy.gpu._color.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&material.copy.gpu.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&second.copy.gpu._color.view),
                },
            ],
        });
        Self {
            context,
            anchor,
            material,
            second_material,
            material_bind,
            params,
            k_fill,
        }
    }
}
#[derive(Clone)]
pub struct PlaneFrameRequest {
    pub(crate) snapshot: Arc<PlaneFrameSnapshot>,
    pub(crate) size: [u32; 2],
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) pipeline: Arc<PlanePipeline>,
}
impl PlaneFrameRequest {
    pub(crate) fn with_choice(&self, choice: PlaneOutputChoice) -> Self {
        let mut r = self.clone();
        r.size = resolve_plane_output_size(
            self.snapshot.params.canvas().size(),
            choice,
            &self.device.limits(),
        );
        r
    }
    pub(crate) fn render(&self) -> Result<Vec<u8>, String> {
        PlaneFrameRenderer::new(self).render()
    }
    pub(crate) fn color_image(&self) -> Result<egui::ColorImage, String> {
        let rgba = self.render()?;
        Ok(egui::ColorImage::from_rgba_unmultiplied(
            [self.size[0] as usize, self.size[1] as usize],
            &rgba,
        ))
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}
pub(crate) struct PlanePipeline {
    #[cfg(test)]
    pub format: wgpu::TextureFormat,
    pub pipeline: wgpu::RenderPipeline,
    material_layout: wgpu::BindGroupLayout,
    uniform_layout: wgpu::BindGroupLayout,
}
impl PlanePipeline {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("plane material"),
            entries: &[
                texture_entry(0),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("plane frame"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plane camera"),
            source: wgpu::ShaderSource::Wgsl(PLANE_SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("plane camera"),
            bind_group_layouts: &[Some(&material_layout), Some(&uniform_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("plane camera"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            #[cfg(test)]
            format,
            pipeline,
            material_layout,
            uniform_layout,
        }
    }
}
#[derive(Default)]
pub(crate) struct PlaneRendererCache {
    pipelines: std::collections::HashMap<wgpu::TextureFormat, Arc<PlanePipeline>>,
    copier: Option<crate::gpu_color_copy::ColorMipCopier>,
}
impl PlaneRendererCache {
    pub(crate) fn pipeline(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Arc<PlanePipeline> {
        self.pipelines
            .entry(format)
            .or_insert_with(|| Arc::new(PlanePipeline::new(device, format)))
            .clone()
    }
    #[cfg(test)]
    pub(crate) fn copy(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture_id: egui::TextureId,
        source: &wgpu::Texture,
        anisotropic: bool,
    ) -> Result<Arc<PlaneGpuCopy>, String> {
        self.copy_slot(device, queue, texture_id, source, anisotropic, 0)
    }
    pub(crate) fn copy_slot(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture_id: egui::TextureId,
        source: &wgpu::Texture,
        anisotropic: bool,
        slot: usize,
    ) -> Result<Arc<PlaneGpuCopy>, String> {
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        let copier = self
            .copier
            .get_or_insert_with(|| crate::gpu_color_copy::ColorMipCopier::new(device));
        let color = copier.copy_color(device, queue, source)?;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("plane trilinear"),
            anisotropy_clamp: if anisotropic { 16 } else { 1 },
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let bytes = color.byte_size();
        if let Some(started) = started {
            crate::perf::event(
                "plane_view",
                "color_copy",
                None,
                0,
                &[
                    ("ms", (started.elapsed().as_secs_f64() * 1000.).into()),
                    ("bytes", bytes.into()),
                    ("slot", (slot as u64).into()),
                    ("width", u64::from(source.width()).into()),
                    ("height", u64::from(source.height()).into()),
                ],
            );
        }
        Ok(Arc::new(PlaneGpuCopy {
            texture_id,
            gpu: PlaneGpuResources {
                _color: color,
                sampler,
            },
            _allocation: PlaneAllocation::new(bytes),
        }))
    }
}
struct PlaneUniform {
    buffer: wgpu::Buffer,
    bind: wgpu::BindGroup,
}
impl PlaneUniform {
    fn new(device: &wgpu::Device, pipeline: &PlanePipeline, params: PlaneRenderParams) -> Self {
        use wgpu::util::DeviceExt;
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("plane private frame"),
            contents: &params.bytes(),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plane private frame"),
            layout: &pipeline.uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        Self { buffer, bind }
    }
}
pub(crate) struct PlaneShaderCallback {
    pub snapshot: Arc<PlaneFrameSnapshot>,
    pipeline: Arc<PlanePipeline>,
    uniform: PlaneUniform,
}
impl PlaneShaderCallback {
    pub(crate) fn new(
        device: &wgpu::Device,
        pipeline: Arc<PlanePipeline>,
        snapshot: Arc<PlaneFrameSnapshot>,
    ) -> Self {
        let uniform = PlaneUniform::new(device, &pipeline, snapshot.params);
        Self {
            snapshot,
            pipeline,
            uniform,
        }
    }
}
impl egui_wgpu::CallbackTrait for PlaneShaderCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        _resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        queue.write_buffer(&self.uniform.buffer, 0, &self.snapshot.params.bytes());
        Vec::new()
    }
    fn paint(
        &self,
        _info: egui::epaint::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&self.pipeline.pipeline);
        pass.set_bind_group(0, &self.snapshot.material_bind, &[]);
        pass.set_bind_group(1, &self.uniform.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plane_shared_wgsl_parses_and_validates() {
        let module =
            wgpu::naga::front::wgsl::parse_str(PLANE_SHADER).expect("shared PlaneView WGSL");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }
    #[test]
    fn plane_output_resolver_preserves_aspect_and_texture_and_padded_buffer_limits() {
        for canvas in [
            Vec2::new(1200., 900.),
            Vec2::new(317., 409.),
            Vec2::new(17000., 9000.),
        ] {
            for texture_limit in [256, 2048, 8192] {
                for buffer_limit in [256 * 256, 16 * 1024 * 1024, 256 * 1024 * 1024] {
                    let limits = wgpu::Limits {
                        max_texture_dimension_2d: texture_limit,
                        max_buffer_size: buffer_limit,
                        ..Default::default()
                    };
                    for choice in [
                        PlaneOutputChoice::Canvas,
                        PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Full),
                        PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Half),
                        PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Quarter),
                        PlaneOutputChoice::Export(crate::export_dialog::ExportScale::LongEdge(
                            1000,
                        )),
                    ] {
                        let [w, h] = resolve_plane_output_size(canvas, choice, &limits);
                        assert!(w > 0 && h > 0 && w.max(h) <= texture_limit);
                        assert!(
                            u64::from((w * 4).div_ceil(256) * 256) * u64::from(h) <= buffer_limit
                        );
                        assert!((w as f32 / h as f32 - canvas.x / canvas.y).abs() < 0.03);
                    }
                }
            }
        }
    }
    #[test]
    fn plane_output_pixel_centers_and_checker_mapping_are_in_canvas_coordinates() {
        let mut params = PlaneRenderParams {
            values: [[0.; 4]; 26],
        };
        params.values[0] = [21., 37., 800., 600.];
        for size in [[800, 600], [1600, 1200], [400, 300]] {
            let mapped = params.for_output(size).values[8];
            let p = egui::pos2(mapped[0] + 0.5 * mapped[2], mapped[1] + 0.5 * mapped[3]);
            assert_eq!(
                p,
                egui::pos2(21. + 400. / size[0] as f32, 37. + 300. / size[1] as f32)
            );
            let center = egui::pos2(
                mapped[0] + (size[0] as f32 / 2.) * mapped[2],
                mapped[1] + (size[1] as f32 / 2.) * mapped[3],
            );
            assert_eq!(center, egui::pos2(421., 337.));
        }
    }
}

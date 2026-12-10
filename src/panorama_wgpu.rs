//! 360 度パノラマビュー (equirectangular projection) の wgpu callback。
//!
//! 設計は [docs/panorama-360-view-plan.md](../docs/panorama-360-view-plan.md) を参照。
//! 構造は [`compare_wgpu`] とほぼ同じだが、以下の点で異なる:
//!
//! - **callback はテクスチャ実体を持たない** (§4.1)。アップロード済み wgpu リソースは
//!   App 側 (`pano_uploaded: Option<Arc<UploadedPanoTexture>>`) で管理し、callback は
//!   毎フレーム `source_key + cache_key` で stale チェックする
//! - **WGSL は equirect の逆射影**を fragment で計算 (§3.3)
//! - 静的リソース ([`PanoStaticGpu`]) は `target_format` 単位で 1 つだけ作る
//! - `BindGroup` は [`UploadedPanoTexture`] 構築時に焼き付ける (毎フレーム再生成しない)
//!
//! Base texture uses a complete mip chain with trilinear filtering. The screen-sized
//! settle overlay remains single-level; anisotropic filtering is not used.

use std::sync::Arc;

const SHADER: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VsOut {
    var positions = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 0.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[vertex_index], 0.0, 1.0);
    out.uv  = uvs[vertex_index];
    return out;
}

struct Params {
    // pose.xyzw = yaw / pitch / fov_y / aspect (radians, viewport_w/viewport_h)
    pose: vec4<f32>,
    // crop.xy = uv_offset (フル球面上での画像左上の位置、[0,1])
    // crop.zw = uv_scale (フル球面に対する画像の覆う範囲、[0,1])
    // フル equirect なら (0, 0, 1, 1)。
    // 部分 FOV equirect (GPano CroppedArea*) は実画像 / フル球面比から計算 (Phase 1.5)。
    crop: vec4<f32>,
    // proj.x = 投影方式コード (PanoProjection::shader_code)
    // proj.y = 投影写像の係数 k = g(fov_y/2) (CPU 側 ProjectionMap と同一値)
    // proj.zw = 予約 (0)
    proj: vec4<f32>,
};

@group(0) @binding(0) var pano_tex: texture_2d<f32>;
@group(0) @binding(1) var pano_samp: sampler;
@group(0) @binding(2) var<uniform> params: Params;

const PI: f32 = 3.141592653589793;
const INV_TWO_PI: f32 = 0.15915494309189535;
const INV_PI: f32 = 0.3183098861837907;

// 投影方式コード。**panorama.rs の PanoProjection::shader_code と 1:1 対応**。
// 片側だけ変えると別の投影で描く。
const PROJ_PERSPECTIVE: u32 = 0u;
const PROJ_STEREOGRAPHIC: u32 = 1u;
const PROJ_EQUIDISTANT: u32 = 2u;
const PROJ_EQUISOLID: u32 = 3u;

struct ProjTheta {
    // 光軸からの入射角 (radians)。
    theta: f32,
    // false = 投影の定義域外 (等距離 / 等立体角の広画角で画面隅が球の裏側より遠くなる)。
    // 魚眼のイメージサークル外と同じ扱いで、呼び出し側が黒を返す。
    valid: bool,
};

// 正規化半径 r (画面中心 0、上下端 1) → 入射角 θ。
// **panorama.rs の ProjectionMap::theta と同じ式**。動画側 (backlog §1.112) の
// 実行時 HLSL へはこの関数をそのまま移す。
fn projection_theta(mode: u32, k: f32, r: f32) -> ProjTheta {
    let arg = r * k;
    var out: ProjTheta;
    if (mode == PROJ_STEREOGRAPHIC) {
        // r = 2f·tan(θ/2): 有限の r は必ず θ < π へ写るので常に有効。
        out.theta = 2.0 * atan(arg);
        out.valid = true;
    } else if (mode == PROJ_EQUIDISTANT) {
        // r = f·θ: θ が π を超えた先は球の裏側より遠い。
        out.theta = arg;
        out.valid = arg <= PI;
    } else if (mode == PROJ_EQUISOLID) {
        // r = 2f·sin(θ/2): |arg| > 1 はイメージサークルの外。
        out.theta = 2.0 * asin(clamp(arg, -1.0, 1.0));
        out.valid = arg <= 1.0;
    } else {
        // PROJ_PERSPECTIVE: r = f·tan θ。θ < π/2 で常に有効。
        out.theta = atan(arg);
        out.valid = true;
    }
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let yaw    = params.pose.x;
    let pitch  = params.pose.y;
    let aspect = params.pose.w;
    let proj_mode = u32(params.proj.x + 0.5);
    let proj_k = params.proj.y;

    // NDC: 中心 (0,0)、Y は上向き正
    let ndc = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
    // 画面上下端を 1 とする像面座標と、その半径 / 方位。
    // 透視投影では normalize(ndc.x*tan_half*aspect, ndc.y*tan_half, -1) と恒等。
    let plane = vec2<f32>(ndc.x * aspect, ndc.y);
    let radius = length(plane);
    let proj = projection_theta(proj_mode, proj_k, radius);
    let sin_theta = sin(proj.theta);
    // radius ≈ 0 は画面中心 (θ ≈ 0) なので光軸そのもの。0 除算を避ける。
    let dir_xy = select(
        vec2<f32>(0.0, 0.0),
        plane / max(radius, 1e-6) * sin_theta,
        radius > 1e-6,
    );
    // sin²+cos² = 1 なので既に単位ベクトル。
    let cam_dir = vec3<f32>(dir_xy.x, dir_xy.y, -cos(proj.theta));

    // pitch (X 軸回転) → yaw (Y 軸回転) を順に適用
    let cp = cos(pitch);
    let sp = sin(pitch);
    let p1 = vec3<f32>(
        cam_dir.x,
        cp * cam_dir.y - sp * cam_dir.z,
        sp * cam_dir.y + cp * cam_dir.z,
    );
    let cy = cos(yaw);
    let sy = sin(yaw);
    let wd = vec3<f32>(
        cy * p1.x + sy * p1.z,
        p1.y,
        -sy * p1.x + cy * p1.z,
    );

    let lon = atan2(wd.x, -wd.z);
    let lat = asin(clamp(wd.y, -1.0, 1.0));
    // フル球面 UV (0..1)
    let sphere_uv = vec2<f32>(lon * INV_TWO_PI + 0.5, 0.5 - lat * INV_PI);
    // atan2のbranch cutではUが1→0へ飛ぶ。textureSampleの暗黙微分へそのまま
    // 渡すと、隣接fragment間の局所差ではなく約1.0の差として粗いmipを選ぶ。
    // Uの周期1を考慮して差を[-0.5, 0.5]へ戻し、textureSampleGradへ明示する。
    // dpdx/dpdyはuniform control flow内で評価し、crop scaleは後段UVと同じく反映する。
    let sphere_dx_raw = dpdx(sphere_uv);
    let sphere_dy_raw = dpdy(sphere_uv);
    let sphere_dx = vec2<f32>(
        sphere_dx_raw.x - round(sphere_dx_raw.x),
        sphere_dx_raw.y,
    );
    let sphere_dy = vec2<f32>(
        sphere_dy_raw.x - round(sphere_dy_raw.x),
        sphere_dy_raw.y,
    );
    let texture_dx = sphere_dx / params.crop.zw;
    let texture_dy = sphere_dy / params.crop.zw;
    // 画像が球面の crop 範囲 (crop.xy ～ crop.xy+crop.zw) しか覆っていない場合に、
    // 球面 UV を画像テクスチャ UV に変換する (Phase 1.5: 部分 FOV equirect 対応)。
    // フル equirect なら crop = (0,0,1,1) で恒等変換。
    let texture_uv_raw = (sphere_uv - params.crop.xy) / params.crop.zw;
    // **crop 時は軸別に half-texel inset で clamp** (Codex P2 第 22/23 ラウンド)。
    //
    // 背景: フル equirect / 垂直 crop は U=Repeat + V=ClampToEdge、水平 crop は
    // U/V=ClampToEdge の bind group を paint 時に選ぶ。前者は U 経度シーム
    // (u=0 と u=1 の連続) を自然にラップし、後者は選択された低LOD mip自身の端で
    // clampして、欠落視野へ反対端が混ざるのを防ぐ。
    //
    // **軸別判定**: 垂直 crop のみ (= DSLR 三脚 nodal panhead 撮影の典型、水平 360° は
    // フルに覆い垂直は天頂 / 地面が抜けている) のとき、U は Repeat の seam wrap が
    // 自然なので clamp しない。第 22 ラウンドの単一 `crop_active` だと U も clamp
    // されてしまい、シーム位置で 1 texel ぶん端色が引き伸ばされて不自然になる。
    // U / V を別フラグで判定して、必要な軸だけ clamp する (第 23 ラウンド反映)。
    //
    // **Linear filter 対応 (half-texel inset)**: level 0では最外側 texelの **中心** に
    // 対応する `[0.5/W, 1 - 0.5/W]` へ寄せる。低LOD時の端処理は上記の
    // ClampToEdge samplerが選択mipの寸法に合わせて保証する。
    //
    // **判定**: `u_crop` / `v_crop` は scale が 1 から離れている (= 部分覆い) または
    // offset が 0 から離れている (= 位置ずれ、稀) のどちらかで真。フル equirect
    // (IDENTITY) は両方とも偽になり、U Repeat の seam wrap + V ClampToEdge という
    // 「平時」の挙動を維持する。
    let u_crop = (params.crop.z < 0.999) || (abs(params.crop.x) > 0.001);
    let v_crop = (params.crop.w < 0.999) || (abs(params.crop.y) > 0.001);
    let dims = vec2<f32>(textureDimensions(pano_tex));
    let half_texel = 0.5 / dims;
    let max_uv = vec2<f32>(1.0, 1.0) - half_texel;
    let texture_uv = vec2<f32>(
        select(
            texture_uv_raw.x,
            clamp(texture_uv_raw.x, half_texel.x, max_uv.x),
            u_crop,
        ),
        select(
            texture_uv_raw.y,
            clamp(texture_uv_raw.y, half_texel.y, max_uv.y),
            v_crop,
        ),
    );
    let sampled = textureSampleGrad(
        pano_tex,
        pano_samp,
        texture_uv,
        texture_dx,
        texture_dy,
    );
    // **早期 return しない**: dpdx / dpdy を uniform control flow 内で評価する契約
    // (上の seam 勾配) を壊さないため、定義域外の判定は最後に色の選択でだけ行う。
    // 不透明の黒は「魚眼のイメージサークル外」で、CPU 側 settle overlay と同じ値。
    return select(vec4<f32>(0.0, 0.0, 0.0, 1.0), sampled, proj.valid);
}
"#;

/// 360 度パノラマビュー callback の本体。
///
/// テクスチャ実体は持たず、`source_key + cache_key` で `UploadedPanoTextureRef`
/// (App 側でアップロード済みのもの) を CallbackResources から引く。
/// stale (補正 / AI / 別画像へナビ) なら `paint` は静かに no-op になり、
/// 8K base が未アップロードのときと同じく描画しない。
#[derive(Clone, Debug)]
pub struct PanoramaShaderCallback {
    /// `App::metadata_cache_key(idx)` の戻り値。どの画像に対応する 360 描画かを表す。
    pub source_key: String,
    /// `(idx_hash, source_kind, adjust_gen, ai_gen)` を u64 にパックしたキー。
    /// `resolve_pano_source` の出力をそのまま焼き付ける (§4.1.2)。
    pub cache_key: u64,
    /// 視点 (yaw / pitch / fov_y / 投影方式)。投影方式まで含めて 1 つの型で持つので、
    /// 方式を足したときに uniform への反映漏れが起きない。
    pub pose: crate::panorama::PanoPose,
    pub aspect: f32,
    /// Phase 1.5 部分 FOV equirect: フル球面 UV → 画像テクスチャ UV 変換。
    /// `crate::panorama::PanoUvTransform::IDENTITY` ならフル equirect。
    /// GPano `CroppedArea*` 宣言から計算 (`App::compute_pano_uv_transform`)。
    pub uv_transform: crate::panorama::PanoUvTransform,
    pub target_format: wgpu::TextureFormat,
}

/// `CallbackResources` 経由で `paint` に渡される、アップロード済みパノラマテクスチャ。
/// App 側で `Option<Arc<UploadedPanoTexture>>` を持ち、毎フレーム CallbackResources に
/// `Arc::clone` を newtype 包んで insert する。
///
/// `uniform` フィールドは両方の `bind_group` の binding(2) に焼き込まれているため、
/// 構造体内で **必ず保持** する必要がある (drop されると bind_group が dangling 化)。
/// 毎フレーム `prepare()` 内で `queue.write_buffer(&uniform, ..)` で yaw/pitch/fov を更新する。
///
/// `target_format` は構築時のフォーマット。`prepare()` で `PanoStaticGpu` を新フォーマット
/// で作り直したとき、`bind_group` の `layout` (= 旧 `PanoStaticGpu.bind_group_layout`) が
/// 不一致になる可能性があるので、stale 判定 (Codex P2 第 19 ラウンド) で使う。
pub struct UploadedPanoTexture {
    pub source_key: String,
    pub cache_key: u64,
    /// The logical key can stay unchanged when AI colorization replaces pixels.
    pub(crate) source_pixels: Arc<egui::ColorImage>,
    pub target_format: wgpu::TextureFormat,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// フル360°または垂直crop専用。U seamを自然に跨ぐRepeat samplerを使う。
    pub repeat_bind_group: wgpu::BindGroup,
    /// 水平crop専用。選択されたmip level自身の端へClampToEdgeする。
    pub horizontal_crop_bind_group: wgpu::BindGroup,
    pub uniform: wgpu::Buffer,
    pub width: u32,
    pub height: u32,
}

/// CallbackResources に insert するための newtype ラッパ。
/// `Arc<UploadedPanoTexture>` をそのまま入れると型 ID が `Arc<...>` で安定しないため、
/// 専用 newtype にしている (compare_wgpu の `CompareGpuResources` と同じ思想)。
pub struct UploadedPanoTextureRef(pub Arc<UploadedPanoTexture>);

/// `target_format` 単位で 1 つだけ作る静的リソース。pipeline / bind_group_layout /
/// Repeat / horizontal-crop sampler を含む。target_format が変わったら作り直す
/// (compare_wgpu と同パターン)。
pub struct PanoStaticGpu {
    pub target_format: wgpu::TextureFormat,
    pub pipeline: wgpu::RenderPipeline,
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub repeat_sampler: wgpu::Sampler,
    pub horizontal_crop_sampler: wgpu::Sampler,
    mipmap_generator: egui_wgpu::MipmapGenerator,
}

impl PanoStaticGpu {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("miv_panorama_shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("miv_panorama_bind_group_layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("miv_panorama_pipeline_layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("miv_panorama_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        // U 方向は経度ラップ (Repeat)、V 方向は極でクランプ (ClampToEdge)。
        // 広角 FOV での強い縮小に備えて、mip level 間も Linear 補間する。
        let repeat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("miv_panorama_repeat_sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        // 水平方向が欠けたpartial panoramaでは、低LODでもそのmip level自身の端に
        // clampする。level 0基準のhalf-texel insetだけではRepeatの反対端が混ざる。
        let horizontal_crop_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("miv_panorama_horizontal_crop_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Self {
            target_format,
            pipeline,
            bind_group_layout,
            repeat_sampler,
            horizontal_crop_sampler,
            mipmap_generator: egui_wgpu::MipmapGenerator::new(device),
        }
    }

    /// 8K (or 任意サイズ) RGBA8 を新規 wgpu テクスチャとしてアップロードし、
    /// bind_group まで作って [`UploadedPanoTexture`] にまとめて返す。
    ///
    /// 呼び出し側 (`App`) は返り値を `Arc` で包んで `pano_uploaded` に格納する。
    /// **テクスチャ寿命**: `UploadedPanoTexture` が drop されると wgpu リソースも
    /// drop される。アップロード元の画素も同一性の比較用に Arc で保持する。
    ///
    /// **コスト見積もり** (8K = 8192×4096 RGBA8 = 134 MB):
    /// - `create_texture`: ~1 ms
    /// - `queue.write_texture`: ~10-30 ms (PCIe 転送)
    /// - mip chain generation: GPU render passes (level 0 に対して約 1/3 texel 追加)
    /// - `create_bind_group`: <1 ms
    pub fn create_uploaded_texture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        source_key: String,
        cache_key: u64,
        source_pixels: Arc<egui::ColorImage>,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> UploadedPanoTexture {
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("miv_panorama_texture"),
            size: extent,
            mip_level_count: egui_wgpu::mip_level_count(width, height),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            extent,
        );
        self.mipmap_generator.generate(device, queue, &texture);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        // Uniform buffer は paint() の前 (prepare()) で毎フレーム write_buffer される。
        // ここでは初期値 0 で作っておく (Params = 3 × vec4<f32> = 48 bytes)。
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("miv_panorama_uniform"),
            size: PANO_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let create_bind_group = |label, sampler: &wgpu::Sampler| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            })
        };
        let repeat_bind_group =
            create_bind_group("miv_panorama_repeat_bind_group", &self.repeat_sampler);
        let horizontal_crop_bind_group = create_bind_group(
            "miv_panorama_horizontal_crop_bind_group",
            &self.horizontal_crop_sampler,
        );

        // uniform は `bind_group` の binding(2) に焼き込まれているので、struct に
        // 保持して dangling 化を防ぐ。`prepare()` 内で `queue.write_buffer` 経由で
        // yaw/pitch/fov を毎フレ更新する。
        UploadedPanoTexture {
            source_key,
            cache_key,
            source_pixels,
            target_format: self.target_format,
            texture,
            view,
            repeat_bind_group,
            horizontal_crop_bind_group,
            uniform,
            width,
            height,
        }
    }
}

impl egui_wgpu::CallbackTrait for PanoramaShaderCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        // 静的リソース (pipeline / layout / sampler) を初回 or target_format 変化時に作る。
        let need_rebuild = callback_resources
            .get::<PanoStaticGpu>()
            .is_none_or(|r| r.target_format != self.target_format);
        if need_rebuild {
            callback_resources.insert(PanoStaticGpu::new(device, self.target_format));
        }

        // 動的: uniform buffer の更新。
        // App 側で `pano_uploaded` の Arc を `UploadedPanoTextureRef` newtype で
        // CallbackResources に毎フレーム挿入している前提。
        if let Some(uploaded) = callback_resources.get::<UploadedPanoTextureRef>() {
            // stale 一致時のみ uniform を書く。`paint` 側でも同じ stale guard を掛けるが、
            // 後のフレームで stale が解消したときに古い pose で 1 フレーム描画する事故を
            // 防ぐため、毎フレ最新 yaw/pitch/fov を流し込んでおく。
            if uploaded.0.source_key == self.source_key && uploaded.0.cache_key == self.cache_key {
                let bytes = pano_uniform_bytes(self.pose, self.aspect, self.uv_transform);
                queue.write_buffer(&uploaded.0.uniform, 0, &bytes);
            }
        }
        let _ = device;
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::epaint::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(resources) = callback_resources.get::<PanoStaticGpu>() else {
            return;
        };
        let Some(uploaded) = callback_resources.get::<UploadedPanoTextureRef>() else {
            // アップロード未完了: 何も描画しない (上位レイヤーで通常の 2D 表示が出る)
            return;
        };
        // stale guard: source_key と cache_key の両方一致を要求 (§4.1)
        if uploaded.0.source_key != self.source_key {
            return;
        }
        if uploaded.0.cache_key != self.cache_key {
            return;
        }
        render_pass.set_pipeline(&resources.pipeline);
        let bind_group = if self.uv_transform.has_horizontal_crop() {
            &uploaded.0.horizontal_crop_bind_group
        } else {
            &uploaded.0.repeat_bind_group
        };
        render_pass.set_bind_group(0, bind_group, &[]);
        render_pass.draw(0..6, 0..1);
    }
}

// ──────────────────────────────────────────────────────────────────
// Phase 2a: settle-refinement overlay (§3.6 / §4.6)
// 8K base の上に、CPU で計算した 1920×960 (or 任意) の RGBA overlay を
// alpha ブレンドして描画する。
// ──────────────────────────────────────────────────────────────────

const SETTLE_OVERLAY_SHADER: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VsOut {
    var positions = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 0.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[vertex_index], 0.0, 1.0);
    out.uv  = uvs[vertex_index];
    return out;
}

struct OverlayParams {
    // x: alpha (0.0 = transparent, 1.0 = full overlay)
    // y/z/w: reserved (0)
    pose: vec4<f32>,
};

@group(0) @binding(0) var overlay_tex: texture_2d<f32>;
@group(0) @binding(1) var overlay_samp: sampler;
@group(0) @binding(2) var<uniform> params: OverlayParams;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let alpha = clamp(params.pose.x, 0.0, 1.0);
    let c = textureSample(overlay_tex, overlay_samp, in.uv);
    return vec4<f32>(c.rgb, c.a * alpha);
}
"#;

/// settle overlay 用静的 GPU リソース。`target_format` 単位で 1 つ。
pub struct SettleOverlayGpu {
    pub target_format: wgpu::TextureFormat,
    pub pipeline: wgpu::RenderPipeline,
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub sampler: wgpu::Sampler,
}

impl SettleOverlayGpu {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("miv_panorama_settle_shader"),
            source: wgpu::ShaderSource::Wgsl(SETTLE_OVERLAY_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("miv_panorama_settle_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("miv_panorama_settle_pl"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("miv_panorama_settle_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("miv_panorama_settle_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        Self {
            target_format,
            pipeline,
            bind_group_layout,
            sampler,
        }
    }

    /// settle overlay RGBA を新規 wgpu テクスチャに格納し bind_group まで作る。
    pub fn create_uploaded_overlay(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> UploadedSettleOverlay {
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("miv_panorama_settle_texture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            extent,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("miv_panorama_settle_uniform"),
            size: 16, // 1 × vec4<f32>
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("miv_panorama_settle_bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        UploadedSettleOverlay {
            target_format: self.target_format,
            texture,
            view,
            bind_group,
            uniform,
            width,
            height,
        }
    }
}

/// settle overlay の wgpu リソース実体 (`SettleOverlay.gpu` に Arc で格納)。
///
/// `target_format` は構築時のフォーマット。`upload_settle_overlay` で
/// `SettleOverlayGpu` を新フォーマットで作り直したとき、`bind_group` の `layout`
/// (= 旧 `SettleOverlayGpu.bind_group_layout`) が不一致になる可能性があるので、
/// stale 判定 (Codex P2 第 2、2026-05) で使う。
pub struct UploadedSettleOverlay {
    pub target_format: wgpu::TextureFormat,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub bind_group: wgpu::BindGroup,
    pub uniform: wgpu::Buffer,
    pub width: u32,
    pub height: u32,
}

/// settle overlay callback (alpha blend で 8K base の上に描画)。
/// 描画 ordering: ui_fullscreen が `try_paint_panorama` 後にこれを emit すれば、
/// egui_wgpu のレンダパス内で同フレーム後段で描かれる。
#[derive(Clone)]
pub struct SettleOverlayCallback {
    pub source_key: String,
    pub cache_key: u64,
    pub pose: crate::panorama::PanoPose,
    pub alpha: f32,
    pub target_format: wgpu::TextureFormat,
    /// `SettleOverlay.gpu` から `Arc::clone` で渡される。
    /// `dyn Any` 内の実型は `UploadedSettleOverlay`。
    pub gpu: Arc<dyn std::any::Any + Send + Sync>,
}

/// CallbackResources に挿入される settle overlay の参照 newtype。
pub struct SettleOverlayRef {
    pub source_key: String,
    pub cache_key: u64,
    pub pose: crate::panorama::PanoPose,
    pub alpha: f32,
    pub gpu: Arc<UploadedSettleOverlay>,
}

impl egui_wgpu::CallbackTrait for SettleOverlayCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let need_rebuild = callback_resources
            .get::<SettleOverlayGpu>()
            .is_none_or(|r| r.target_format != self.target_format);
        if need_rebuild {
            callback_resources.insert(SettleOverlayGpu::new(device, self.target_format));
        }
        // 内部実型 (UploadedSettleOverlay) を Arc downcast で取り出す
        let Ok(uploaded) = self.gpu.clone().downcast::<UploadedSettleOverlay>() else {
            return Vec::new();
        };
        // **target_format 不一致 guard** (Codex P2 第 3 ラウンド、2026-05):
        // `UploadedSettleOverlay.bind_group` は **構築時の SettleOverlayGpu の
        // bind_group_layout** に焼き込まれている。target_format が変化してこのフレで
        // pipeline を作り直した場合、旧 bind_group を新 pipeline と組み合わせると
        // wgpu の validation で reject される可能性があり、たとえ通っても layout 互換性が
        // 怪しい。確実に skip して、次回 `upload_settle_overlay` で新 format の
        // UploadedSettleOverlay が来るまで何も描かない (= 8K base 単独表示)。
        if uploaded.target_format != self.target_format {
            callback_resources.remove::<SettleOverlayRef>();
            return Vec::new();
        }
        // alpha を uniform に書く
        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&self.alpha.to_ne_bytes());
        queue.write_buffer(&uploaded.uniform, 0, &bytes);
        // 毎フレ ref を CallbackResources に挿入 (paint で使う)
        callback_resources.insert(SettleOverlayRef {
            source_key: self.source_key.clone(),
            cache_key: self.cache_key,
            pose: self.pose,
            alpha: self.alpha,
            gpu: uploaded,
        });
        let _ = device;
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::epaint::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(resources) = callback_resources.get::<SettleOverlayGpu>() else {
            return;
        };
        let Some(overlay_ref) = callback_resources.get::<SettleOverlayRef>() else {
            return;
        };
        // stale guard
        if overlay_ref.source_key != self.source_key
            || overlay_ref.cache_key != self.cache_key
            || overlay_ref.pose != self.pose
        {
            return;
        }
        render_pass.set_pipeline(&resources.pipeline);
        render_pass.set_bind_group(0, &overlay_ref.gpu.bind_group, &[]);
        render_pass.draw(0..6, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::{PANO_UNIFORM_BYTES, SHADER, pano_uniform_bytes};
    use crate::panorama::{PanoPose, PanoProjection, PanoUvTransform};

    #[test]
    fn panorama_shader_uses_wrapped_explicit_gradients() {
        assert!(SHADER.contains("sphere_dx_raw.x - round(sphere_dx_raw.x)"));
        assert!(SHADER.contains("sphere_dy_raw.x - round(sphere_dy_raw.x)"));
        assert!(SHADER.contains("textureSampleGrad"));
        assert!(SHADER.contains("texture_dx,\n        texture_dy,"));
        assert!(!SHADER.contains("textureSampleLevel"));
        assert!(!SHADER.contains("lod_bias"));
    }

    /// 投影モードを足しても、定義域外の判定で `fs_main` から早期 return しないこと。
    /// return すると seam 勾配の `dpdx` / `dpdy` が uniform control flow から外れる。
    #[test]
    fn panorama_shader_defers_projection_domain_check_to_final_select() {
        let body = SHADER.split_once("fn fs_main").expect("fs_main present").1;
        // Comments mention the rule, so strip them before counting statements.
        let code: String = body
            .lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(
                "
",
            );
        assert_eq!(
            code.matches("return").count(),
            1,
            "fs_main must have exactly one return so dpdx/dpdy stay in uniform control flow"
        );
        assert!(body.contains("select(vec4<f32>(0.0, 0.0, 0.0, 1.0), sampled, proj.valid)"));
    }

    /// WGSL の分岐が `PanoProjection::shader_code` と同じ番号を使っていること。
    #[test]
    fn panorama_shader_projection_codes_match_rust() {
        for (mode, name) in [
            (PanoProjection::Perspective, "PROJ_PERSPECTIVE"),
            (PanoProjection::Stereographic, "PROJ_STEREOGRAPHIC"),
            (PanoProjection::Equidistant, "PROJ_EQUIDISTANT"),
            (PanoProjection::EquisolidAngle, "PROJ_EQUISOLID"),
        ] {
            let decl = format!("const {name}: u32 = {}u;", mode.shader_code());
            assert!(SHADER.contains(&decl), "missing or renumbered: {decl}");
        }
    }

    #[test]
    fn panorama_uniform_contains_pose_crop_and_projection() {
        let pose = PanoPose::new(0.0, 0.0, 1.0, PanoProjection::Perspective);
        let default_bytes = pano_uniform_bytes(pose, 1.0, PanoUvTransform::IDENTITY);
        assert_eq!(default_bytes.len(), PANO_UNIFORM_BYTES);
        assert_eq!(
            f32::from_ne_bytes(default_bytes[24..28].try_into().unwrap()),
            1.0
        );
        // proj.x = 方式コード、proj.y = k = g(fov_y/2)
        assert_eq!(
            f32::from_ne_bytes(default_bytes[32..36].try_into().unwrap()),
            0.0
        );
        assert!(
            (f32::from_ne_bytes(default_bytes[36..40].try_into().unwrap()) - 0.5_f32.tan()).abs()
                < 1e-6
        );

        let stereo = PanoPose::new(0.0, 0.0, 1.0, PanoProjection::Stereographic);
        let stereo_bytes = pano_uniform_bytes(stereo, 1.0, PanoUvTransform::IDENTITY);
        assert_eq!(
            f32::from_ne_bytes(stereo_bytes[32..36].try_into().unwrap()),
            1.0
        );
        assert!(
            (f32::from_ne_bytes(stereo_bytes[36..40].try_into().unwrap()) - 0.25_f32.tan()).abs()
                < 1e-6
        );

        let module = wgpu::naga::front::wgsl::parse_str(SHADER).expect("parse panorama WGSL");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("validate panorama WGSL");
    }
}

/// `Params` uniform のバイト長 (3 × vec4<f32> = 12 floats)。
pub const PANO_UNIFORM_BYTES: usize = 48;

#[cfg(test)]
mod gpu_tests {
    use super::*;
    use crate::egui037_stage4_gpu_tests::{FORMAT, OffscreenGpu, assert_rgba, callback};
    use crate::panorama::{PanoPose, PanoProjection, PanoUvTransform};

    #[test]
    fn panorama_offscreen_callbacks_composite_settle_alpha_zero_half_and_one() {
        let mut gpu = OffscreenGpu::new();
        let base_gpu = PanoStaticGpu::new(&gpu.device, FORMAT);
        let uploaded = Arc::new(base_gpu.create_uploaded_texture(
            &gpu.device,
            &gpu.queue,
            "stage4-panorama".to_owned(),
            41,
            Arc::new(egui::ColorImage::new(
                [8, 4],
                vec![egui::Color32::from_rgb(20, 40, 80); 32],
            )),
            8,
            4,
            &[20, 40, 80, 255].repeat(32),
        ));
        gpu.renderer.callback_resources.insert(base_gpu);
        gpu.renderer
            .callback_resources
            .insert(UploadedPanoTextureRef(uploaded));
        let settle_gpu = SettleOverlayGpu::new(&gpu.device, FORMAT);
        let overlay = Arc::new(settle_gpu.create_uploaded_overlay(
            &gpu.device,
            &gpu.queue,
            4,
            4,
            &[220, 140, 40, 255].repeat(16),
        ));
        gpu.renderer.callback_resources.insert(settle_gpu);
        let pose = PanoPose::new(0.0, 0.0, 1.0, PanoProjection::Perspective);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(4.0, 4.0));
        for (alpha, expected) in [
            (0.0, [20, 40, 80, 255]),
            (0.5, [120, 90, 60, 255]),
            (1.0, [220, 140, 40, 255]),
        ] {
            let jobs = [
                callback(
                    rect,
                    PanoramaShaderCallback {
                        source_key: "stage4-panorama".to_owned(),
                        cache_key: 41,
                        pose,
                        aspect: 1.0,
                        uv_transform: PanoUvTransform::IDENTITY,
                        target_format: FORMAT,
                    },
                ),
                callback(
                    rect,
                    SettleOverlayCallback {
                        source_key: "stage4-panorama".to_owned(),
                        cache_key: 41,
                        pose,
                        alpha,
                        target_format: FORMAT,
                        gpu: overlay.clone(),
                    },
                ),
            ];
            let pixels = gpu.render(&jobs, [4, 4], [0, 0, 0, 0]);
            for pixel in pixels {
                assert_rgba(pixel, expected);
            }
        }
    }
}

/// `Params` uniform 用バイト列 (3 × vec4<f32> = 12 floats、48 bytes)。
///
/// レイアウト:
/// - bytes[0..16]: pose = (yaw, pitch, fov_y, aspect)
/// - bytes[16..32]: crop = (u_offset, v_offset, u_scale, v_scale)
/// - bytes[32..48]: proj = (mode_code, k, 0, 0)
///
/// `k` は CPU 側 [`crate::panorama::ProjectionMap`] が持つ係数そのもの。シェーダで
/// `fov_y` から作り直さないのは、CPU の settle overlay と GPU の base が別々に
/// `tan` を評価して幾何がわずかにずれるのを避けるため。
pub fn pano_uniform_bytes(
    pose: crate::panorama::PanoPose,
    aspect: f32,
    uv_transform: crate::panorama::PanoUvTransform,
) -> [u8; PANO_UNIFORM_BYTES] {
    let map = pose.map();
    let float_values = [
        pose.yaw,
        pose.pitch,
        pose.fov_y,
        aspect,
        uv_transform.u_offset,
        uv_transform.v_offset,
        uv_transform.u_scale,
        uv_transform.v_scale,
        pose.projection.shader_code() as f32,
        map.coefficient(),
        0.0,
        0.0,
    ];
    let mut bytes = [0u8; PANO_UNIFORM_BYTES];
    for (i, v) in float_values.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
    }
    bytes
}

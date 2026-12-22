//! wgpu によるマップ描画。
//!
//! - GPU リソース ([`MapGpu`]) は `egui_wgpu::Renderer::callback_resources` に 1 つだけ保持し、
//!   フレーム間で再利用する。
//! - ID テクスチャは `world.id_texture_dirty`、3 つの LUT は `world.lookup_dirty` が立っているか、
//!   アプリが保持するマップモード (外交マップでは関係の世代も) が最後に転送した LUT と違うときだけ [`sync_world`] で転送し、
//!   転送後にフラグを下ろす (マップモードは `World` の外にあるので、モード変更の検知は `MapGpu` が持つ)。
//!   パン・ズーム・ホバー・アイドルでは 64 bytes の uniform バッファ以外は一切転送しない。
//! - 実際の描画は [`MapCallback`] (`egui_wgpu::CallbackTrait`) が CentralPanel の矩形へ行う。

use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};
use gsg_core::{MapMode, ScenarioDisplay, World, LUT_HEIGHT, LUT_WIDTH};

use crate::camera::Camera2D;
use crate::ui::diplomacy_map::Scene;

/// シェーダーソース (ビルド時埋め込み)。同梱シナリオはすべてこれを使い、海の色だけを `display.sea_color` で変える。
pub const MAP_SHADER_SOURCE: &str = include_str!("../../../assets/shaders/map.wgsl");

/// `map.wgsl` の `Uniforms` と 1:1 対応する uniform ブロック (64 bytes, 16 byte 境界)。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct MapUniforms {
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    /// 論理ポイント 1 つあたりの UV 幅。
    pub uv_per_px: [f32; 2],
    pub map_size: [f32; 2],
    pub zoom: f32,
    pub hovered_prov_id: u32,
    pub selected_prov_id: u32,
    /// bit0: レンダーターゲットが sRGB フォーマット ([`FLAG_SRGB_TARGET`])。
    pub flags: u32,
    /// 陣営選択中などに二重輪郭で強調する最上位 `RealmId` (`0` = なし)。
    pub focused_realm_id: u32,
    /// 海と地図の外の表示色 (sRGB、`0.0..=1.0`。[`sea_color`])。
    pub sea_color: [f32; 3],
}

/// [`MapUniforms::flags`]: レンダーターゲットが sRGB。
pub const FLAG_SRGB_TARGET: u32 = 1;
/// [`MapUniforms::flags`]: 横方向 (X) ループ有効。
pub const FLAG_WRAP_X: u32 = 2;
/// [`MapUniforms::flags`]: 縦方向 (Y) ループ有効。
pub const FLAG_WRAP_Y: u32 = 4;
/// [`MapUniforms::flags`]: 外交マップ (包囲網の枠を描き、ステート境を省く)。
pub const FLAG_DIPLOMACY: u32 = 8;

/// `display.sea_color` を書いていないシナリオの海の色。
pub const DEFAULT_SEA_COLOR: [f32; 3] = [0.680, 0.820, 0.930];

/// シナリオの海の表示色 (`scenario.json` の `display.sea_color`。無ければ [`DEFAULT_SEA_COLOR`])。
pub fn sea_color(display: Option<&ScenarioDisplay>) -> [f32; 3] {
    display.and_then(|d| d.sea_color).map_or(DEFAULT_SEA_COLOR, |rgb| rgb.map(|c| f32::from(c) / 255.0))
}

const _: () = assert!(std::mem::size_of::<MapUniforms>() == 64);
const _: () = assert!(std::mem::size_of::<MapUniforms>().is_multiple_of(16));

impl MapUniforms {
    /// カメラ状態から uniform を組み立てる。
    pub fn new(
        camera: &Camera2D,
        viewport_size: egui::Vec2,
        map_size: (u32, u32),
        hovered: u16,
        selected: u16,
        focused_realm: u16,
        sea_color: [f32; 3],
    ) -> Self {
        let (uv_min, uv_max) = camera.visible_uv_bounds(viewport_size, map_size);
        let mut flags = 0u32;
        if camera.wrap_x {
            flags |= FLAG_WRAP_X;
        }
        if camera.wrap_y {
            flags |= FLAG_WRAP_Y;
        }
        Self {
            uv_min,
            uv_max,
            uv_per_px: camera.uv_per_point(viewport_size, map_size),
            map_size: [map_size.0.max(1) as f32, map_size.1.max(1) as f32],
            zoom: camera.zoom,
            hovered_prov_id: u32::from(hovered),
            selected_prov_id: u32::from(selected),
            flags,
            focused_realm_id: u32::from(focused_realm),
            sea_color,
        }
    }
}

/// ID テクスチャ寸法・データ長の検証エラー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdTexValidationError {
    ZeroDimension,
    Oversized { width: u32, height: u32, max_dim: u32 },
    GridLenMismatch { expected: Option<usize>, actual: usize },
}

/// ID テクスチャ (`R16Uint`) を GPU へ転送する前に寸法とグリッド長を検証する。
pub fn validate_id_texture_dims(
    w: u32,
    h: u32,
    grid_len: usize,
    max_dim: u32,
) -> Result<(), IdTexValidationError> {
    if w == 0 || h == 0 {
        return Err(IdTexValidationError::ZeroDimension);
    }
    if w > max_dim || h > max_dim {
        return Err(IdTexValidationError::Oversized {
            width: w,
            height: h,
            max_dim,
        });
    }
    let expected = (w as usize).checked_mul(h as usize);
    if expected != Some(grid_len) {
        return Err(IdTexValidationError::GridLenMismatch {
            expected,
            actual: grid_len,
        });
    }
    Ok(())
}

/// GPU 転送のデバッグ統計 (HUD 表示用)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuStats {
    /// LUT 3 枚の転送回数 (1 回の転送で 3 枚まとめて 1 カウント)。
    pub lut_upload_count: u64,
    /// ID テクスチャの転送回数。
    pub id_upload_count: u64,
    /// 現在の ID テクスチャ解像度。
    pub id_tex_size: (u32, u32),
    /// 直近の ID テクスチャ同期で GPU の `max_texture_dimension_2d` を超えた場合の `((width, height), max_dim)`。
    pub id_tex_oversized: Option<((u32, u32), u32)>,
}

/// `callback_resources` に保持する GPU リソース一式。
pub struct MapGpu {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    id_tex: wgpu::Texture,
    primary_lut: wgpu::Texture,
    secondary_lut: wgpu::Texture,
    hierarchy_lut: wgpu::Texture,
    flags_lut: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    srgb_target: bool,
    stats: GpuStats,
    /// 最後に転送した LUT の種類 (`None` = 未転送)。
    lut_key: Option<LutKey>,
}

/// 地図の塗り方。外交マップは、中心の国から見た関係をまとめた [`Scene`] を渡す。
#[derive(Clone, Copy)]
pub enum MapLayer<'a> {
    Core(MapMode),
    Diplomacy(&'a Scene),
}

/// 転送済みの LUT と比べるためのキー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LutKey {
    Core(MapMode),
    Diplomacy { generation: u64 },
}

impl MapLayer<'_> {
    fn key(self) -> LutKey {
        match self {
            MapLayer::Core(mode) => LutKey::Core(mode),
            MapLayer::Diplomacy(scene) => LutKey::Diplomacy { generation: scene.generation() },
        }
    }
}

fn lut_extent() -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: LUT_WIDTH as u32,
        height: LUT_HEIGHT as u32,
        depth_or_array_layers: 1,
    }
}

fn create_texture(
    device: &wgpu::Device,
    label: &str,
    size: wgpu::Extent3d,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn write_texture(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    data: &[u8],
    bytes_per_pixel: u32,
    size: wgpu::Extent3d,
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * bytes_per_pixel),
            rows_per_image: Some(size.height),
        },
        size,
    );
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

impl MapGpu {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, shader_source: &str) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gsg map shader"),
            source: wgpu::ShaderSource::Wgsl(shader_source.into()),
        });

        let uint = wgpu::TextureSampleType::Uint;
        // textureLoad しか使わないので filterable は不要。
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gsg map bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<MapUniforms>() as u64),
                    },
                    count: None,
                },
                texture_entry(1, uint),
                texture_entry(2, float),
                texture_entry(3, float),
                texture_entry(4, uint),
                texture_entry(5, uint),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gsg map pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gsg map pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gsg map uniforms"),
            size: std::mem::size_of::<MapUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let one = wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        };
        let id_tex = create_texture(device, "gsg id_tex (placeholder)", one, wgpu::TextureFormat::R16Uint);
        let primary_lut = create_texture(device, "gsg primary_lut", lut_extent(), wgpu::TextureFormat::Rgba8Unorm);
        let secondary_lut =
            create_texture(device, "gsg secondary_lut", lut_extent(), wgpu::TextureFormat::Rgba8Unorm);
        let hierarchy_lut =
            create_texture(device, "gsg hierarchy_lut", lut_extent(), wgpu::TextureFormat::Rgba16Uint);
        let flags_lut =
            create_texture(device, "gsg flags_lut", lut_extent(), wgpu::TextureFormat::R8Uint);

        let bind_group = Self::make_bind_group(
            device,
            &bind_group_layout,
            &uniform_buffer,
            [&id_tex, &primary_lut, &secondary_lut, &hierarchy_lut, &flags_lut],
        );

        Self {
            pipeline,
            bind_group_layout,
            uniform_buffer,
            id_tex,
            primary_lut,
            secondary_lut,
            hierarchy_lut,
            flags_lut,
            bind_group,
            srgb_target: target_format.is_srgb(),
            stats: GpuStats::default(),
            lut_key: None,
        }
    }

    fn make_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform_buffer: &wgpu::Buffer,
        textures: [&wgpu::Texture; 5],
    ) -> wgpu::BindGroup {
        let views = textures.map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()));
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform_buffer.as_entire_binding(),
        }];
        entries.extend(views.iter().enumerate().map(|(i, view)| wgpu::BindGroupEntry {
            binding: i as u32 + 1,
            resource: wgpu::BindingResource::TextureView(view),
        }));
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gsg map bind group"),
            layout,
            entries: &entries,
        })
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        self.bind_group = Self::make_bind_group(
            device,
            &self.bind_group_layout,
            &self.uniform_buffer,
            [
                &self.id_tex,
                &self.primary_lut,
                &self.secondary_lut,
                &self.hierarchy_lut,
                &self.flags_lut,
            ],
        );
    }

    /// LUT を再転送する必要があるか (`World` の dirty フラグ、またはマップモード変更)。
    fn lut_needs_upload(&self, world: &World, layer: MapLayer<'_>) -> bool {
        world.lookup_dirty || self.lut_key != Some(layer.key())
    }

    /// dirty フラグ / マップモード変更に応じて ID テクスチャ / LUT を転送し、フラグを下ろす。
    fn sync(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, world: &mut World, layer: MapLayer<'_>) {
        if world.id_texture_dirty {
            let (w, h) = (world.map_width, world.map_height);
            let max_dim = device.limits().max_texture_dimension_2d;
            match validate_id_texture_dims(w, h, world.id_grid.len(), max_dim) {
                Ok(()) => {
                    self.stats.id_tex_oversized = None;
                    if self.stats.id_tex_size != (w, h) {
                        // 解像度が変わった (初回 / reload) → テクスチャと BindGroup を作り直す。
                        let size = wgpu::Extent3d {
                            width: w,
                            height: h,
                            depth_or_array_layers: 1,
                        };
                        self.id_tex = create_texture(device, "gsg id_tex", size, wgpu::TextureFormat::R16Uint);
                        self.stats.id_tex_size = (w, h);
                        self.rebuild_bind_group(device);
                    }
                    write_texture(
                        queue,
                        &self.id_tex,
                        bytemuck::cast_slice(&world.id_grid),
                        2,
                        wgpu::Extent3d {
                            width: w,
                            height: h,
                            depth_or_array_layers: 1,
                        },
                    );
                    self.stats.id_upload_count += 1;
                }
                Err(IdTexValidationError::Oversized { width, height, max_dim }) => {
                    self.stats.id_tex_oversized = Some(((width, height), max_dim));
                    if self.stats.id_tex_size != (1, 1) {
                        // 旧マップの亡霊描画と通常マップ復帰時の write_texture 検証エラーを防ぐため 1×1 の海へリセットする。
                        let one = wgpu::Extent3d {
                            width: 1,
                            height: 1,
                            depth_or_array_layers: 1,
                        };
                        self.id_tex = create_texture(device, "gsg id_tex (placeholder)", one, wgpu::TextureFormat::R16Uint);
                        write_texture(queue, &self.id_tex, bytemuck::bytes_of(&0u16), 2, one);
                        self.stats.id_tex_size = (1, 1);
                        self.rebuild_bind_group(device);
                    }
                }
                Err(IdTexValidationError::ZeroDimension | IdTexValidationError::GridLenMismatch { .. }) => {
                    self.stats.id_tex_oversized = None;
                }
            }
            world.id_texture_dirty = false;
        }

        if self.lut_needs_upload(world, layer) {
            let tables = layer_lookup(world, layer);
            write_texture(queue, &self.primary_lut, &tables.primary, 4, lut_extent());
            write_texture(queue, &self.secondary_lut, &tables.secondary, 4, lut_extent());
            write_texture(
                queue,
                &self.hierarchy_lut,
                bytemuck::cast_slice(&tables.hierarchy),
                8,
                lut_extent(),
            );
            write_texture(queue, &self.flags_lut, &tables.flags, 1, lut_extent());
            self.stats.lut_upload_count += 1;
            self.lut_key = Some(layer.key());
            world.lookup_dirty = false;
        }
    }
}

/// `layer` の表示用の LUT。
pub fn layer_lookup(world: &World, layer: MapLayer<'_>) -> gsg_core::LookupTables {
    match layer {
        MapLayer::Core(mode) => display_lookup(world, mode),
        MapLayer::Diplomacy(scene) => scene.lookup(world),
    }
}

/// 表示用の LUT。コアの `build_lookup` に、地方 (State) マップモードの所有の混在表示を足す (M5b Step 3)。
///
/// 国家モードは県の所有 (`World::province_owner`。割譲の上書き込み) で塗られるのでそのままでよい。
/// 地方モードは地方ごとの固定色で、占領の斜線も出さないので、割譲された県 (所有の上書きのある県) は
/// 地方の色と新しい所有国の色の斜線にして、1 つの地方に所有が混ざっていることを見せる
/// (斜線は国家モードの占領と同じ仕組み: `primary.a = 255` で `secondary` の色と縞にする)。
pub fn display_lookup(world: &World, mode: MapMode) -> gsg_core::LookupTables {
    let mut tables = world.build_lookup(mode);
    if mode == MapMode::State {
        for (&province, &owner) in world.owner_overrides() {
            let i = usize::from(province.0) * 4;
            let color = world.realm(world.top_realm(owner)).map_or([0, 0, 0], |r| r.color);
            if let (Some(p), Some(s)) = (tables.primary.get_mut(i..i + 4), tables.secondary.get_mut(i..i + 4)) {
                p[3] = 255;
                s.copy_from_slice(&[color[0], color[1], color[2], 255]);
            }
        }
    }
    tables
}

/// シナリオ独自のシェーダー (`<assets>/shaders/map.wgsl`)。無ければ `None` で、組み込みを使う。
pub fn custom_shader(assets_dir: &std::path::Path) -> Option<String> {
    gsg_core::vfs::read_to_string(&assets_dir.join("shaders").join("map.wgsl")).ok()
}

/// 起動時に GPU リソースを作成して `callback_resources` に登録する (`None` なら組み込みシェーダー)。
pub fn init_with_shader(render_state: &egui_wgpu::RenderState, shader_source: Option<&str>) {
    let source = shader_source.unwrap_or(MAP_SHADER_SOURCE);
    let gpu = MapGpu::new(&render_state.device, render_state.target_format, source);
    render_state.renderer.write().callback_resources.insert(gpu);
}

/// 起動時に GPU リソースを作成して `callback_resources` に登録する (既定シェーダー)。
#[allow(dead_code)]
pub fn init(render_state: &egui_wgpu::RenderState) {
    init_with_shader(render_state, None);
}

/// ワールドの dirty フラグとアプリのマップモードを見て、必要なときだけ GPU 転送する。転送統計を返す。
///
/// `queue.write_texture` はキューに積まれ、同フレームの egui 描画 submit より前に反映される。
pub fn sync_world(render_state: &egui_wgpu::RenderState, world: &mut World, layer: MapLayer<'_>) -> GpuStats {
    let mut renderer = render_state.renderer.write();
    match renderer.callback_resources.get_mut::<MapGpu>() {
        Some(gpu) => {
            if world.id_texture_dirty || gpu.lut_needs_upload(world, layer) {
                gpu.sync(&render_state.device, &render_state.queue, world, layer);
            }
            gpu.stats
        }
        None => GpuStats::default(),
    }
}

/// CentralPanel のマップ矩形へ描画するペイントコールバック。毎フレーム uniform だけを更新する。
pub struct MapCallback {
    pub uniforms: MapUniforms,
}

impl egui_wgpu::CallbackTrait for MapCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(gpu) = callback_resources.get::<MapGpu>() {
            let mut uniforms = self.uniforms;
            if gpu.srgb_target {
                uniforms.flags |= FLAG_SRGB_TARGET;
            }
            queue.write_buffer(&gpu.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        // egui-wgpu がビューポートをコールバック矩形に、シザーをクリップ矩形に設定済み。
        if let Some(gpu) = callback_resources.get::<MapGpu>() {
            render_pass.set_pipeline(&gpu.pipeline);
            render_pass.set_bind_group(0, &gpu.bind_group, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }
}

/// `rect` にマップを描くシェイプを追加する。
pub fn paint_map(painter: &egui::Painter, rect: egui::Rect, uniforms: MapUniforms) {
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, MapCallback { uniforms }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::wgpu::naga;

    fn parse_and_validate() -> (naga::Module, naga::valid::ModuleInfo) {
        let module = naga::front::wgsl::parse_str(MAP_SHADER_SOURCE).expect("WGSL parse error");
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .expect("WGSL validation error");
        (module, info)
    }

    #[test]
    fn shader_is_valid_wgsl() {
        let (module, _) = parse_and_validate();
        let names: Vec<_> = module.entry_points.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"vs_main") && names.contains(&"fs_main"));
    }

    /// 同梱シナリオは組み込みのシェーダーを使い、海の色はデータから取る。
    #[test]
    fn bundled_scenarios_share_the_builtin_shader_and_take_the_sea_color_from_data() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        // UI の `MAP_BG` (結果共有カードの海など) と同じ色。
        let map_bg = crate::ui::theme::MAP_BG;
        let map_bg = [map_bg.r(), map_bg.g(), map_bg.b()].map(|c| f32::from(c) / 255.0);
        for (dir, expected) in [
            ("prototype", map_bg),
            ("japan_regions", map_bg),
            ("examples/fictional_continent", DEFAULT_SEA_COLOR),
        ] {
            let dir = assets.join(dir);
            assert_eq!(custom_shader(&dir), None, "{dir:?}: シェーダーを複製しない");
            let display = gsg_core::load_scenario_display(&dir).unwrap();
            assert_eq!(sea_color(display.as_ref()), expected, "{dir:?}");
        }
        assert_eq!(sea_color(None), DEFAULT_SEA_COLOR);
    }

    /// 外部のシナリオは、独自の `shaders/map.wgsl` を置いて組み込みと差し替えられる。
    #[test]
    fn an_external_scenario_can_bring_its_own_shader() {
        let dir = crate::tests::TestTempDir::new("gsg_custom_shader");
        assert_eq!(custom_shader(&dir), None);
        std::fs::create_dir_all(dir.join("shaders")).unwrap();
        std::fs::write(dir.join("shaders/map.wgsl"), "// custom").unwrap();
        assert_eq!(custom_shader(&dir).as_deref(), Some("// custom"));
    }

    #[test]
    fn uniform_layout_matches_wgsl() {
        let (module, _) = parse_and_validate();
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Uniforms"))
            .expect("Uniforms struct");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("Uniforms is not a struct");
        };
        assert_eq!(*span as usize, std::mem::size_of::<MapUniforms>());
        let offsets: Vec<(String, u32)> = members
            .iter()
            .map(|m| (m.name.clone().unwrap_or_default(), m.offset))
            .collect();
        let expected = [
            ("uv_min", std::mem::offset_of!(MapUniforms, uv_min)),
            ("uv_max", std::mem::offset_of!(MapUniforms, uv_max)),
            ("uv_per_px", std::mem::offset_of!(MapUniforms, uv_per_px)),
            ("map_size", std::mem::offset_of!(MapUniforms, map_size)),
            ("zoom", std::mem::offset_of!(MapUniforms, zoom)),
            ("hovered_prov_id", std::mem::offset_of!(MapUniforms, hovered_prov_id)),
            ("selected_prov_id", std::mem::offset_of!(MapUniforms, selected_prov_id)),
            ("flags", std::mem::offset_of!(MapUniforms, flags)),
            ("focused_realm_id", std::mem::offset_of!(MapUniforms, focused_realm_id)),
            ("sea_r", std::mem::offset_of!(MapUniforms, sea_color)),
            ("sea_g", std::mem::offset_of!(MapUniforms, sea_color) + 4),
            ("sea_b", std::mem::offset_of!(MapUniforms, sea_color) + 8),
        ];
        assert_eq!(offsets.len(), expected.len());
        for ((name, off), (ename, eoff)) in offsets.iter().zip(expected) {
            assert_eq!(name, ename);
            assert_eq!(*off as usize, eoff, "offset of {name}");
        }
    }

    /// uniform の `flags` のビットがシェーダーと一致する。
    #[test]
    fn uniform_flags_match_wgsl() {
        let (module, _) = parse_and_validate();
        for (name, flag) in [
            ("FLAG_SRGB_TARGET", FLAG_SRGB_TARGET),
            ("FLAG_WRAP_X", FLAG_WRAP_X),
            ("FLAG_WRAP_Y", FLAG_WRAP_Y),
            ("FLAG_DIPLOMACY", FLAG_DIPLOMACY),
        ] {
            assert_eq!(wgsl_u32_const(&module, name), flag, "{name}");
        }
    }

    /// 二重輪郭 (C2) は、強調する国があるときにマップモードや県境までの距離で省かない。
    /// 輪郭の半径は海岸線・国境より広いので、国境の判定で画素を絞ると輪郭の外側が欠ける。
    #[test]
    fn focus_outline_is_not_skipped_by_map_mode_or_border_distance() {
        let guard = MAP_SHADER_SOURCE
            .lines()
            .find(|l| l.trim_start().starts_with("if (u.focused_realm_id"))
            .expect("二重輪郭の分岐");
        assert_eq!(guard.trim(), "if (u.focused_realm_id != 0u) {");
        for later in ["let r_focus_in =", "let r_focus_out ="] {
            assert!(MAP_SHADER_SOURCE.contains(later), "{later}");
        }
    }

    /// WGSL のモジュール定数 `name` の値 (u32 リテラル) を naga で読む。
    fn wgsl_u32_const(module: &naga::Module, name: &str) -> u32 {
        let (_, c) = module
            .constants
            .iter()
            .find(|(_, c)| c.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("WGSL 定数 {name} が無い"));
        match module.global_expressions[c.init] {
            naga::Expression::Literal(naga::Literal::U32(v)) => v,
            ref e => panic!("{name} は u32 リテラルではない: {e:?}"),
        }
    }

    #[test]
    fn shader_province_flags_match_core_flags_lut() {
        let (module, _) = parse_and_validate();
        assert_eq!(wgsl_u32_const(&module, "PROV_FLAG_SEA"), u32::from(gsg_core::PROVINCE_FLAG_SEA));
        assert_eq!(wgsl_u32_const(&module, "PROV_FLAG_LAKE"), u32::from(gsg_core::PROVINCE_FLAG_LAKE));
        assert_eq!(
            wgsl_u32_const(&module, "PROV_FLAG_IMPASSABLE"),
            u32::from(gsg_core::PROVINCE_FLAG_IMPASSABLE)
        );

        // flags_lut の中身: シェーダーの判定 (SEA ビットで水色、LAKE で湖色、IMPASSABLE で暗色+斜線) と
        // 一致するビットが各種別に立つこと。湖は海岸線処理を海と共有するため SEA も立つ。
        let mut world = World::empty([0, 0, 0]);
        for (i, kind) in [
            gsg_core::ProvinceKind::Land,
            gsg_core::ProvinceKind::Sea,
            gsg_core::ProvinceKind::Lake,
            gsg_core::ProvinceKind::Impassable,
        ]
        .into_iter()
        .enumerate()
        {
            world.provinces.push(gsg_core::Province {
                id: gsg_core::ProvinceId(i as u16 + 1),
                name: format!("p{}", i + 1),
                rgb: [i as u8 + 1, 0, 0],
                kind,
                state_id: None,
                controller: None,
            });
        }
        let lut = world.build_flags_lut();
        let sea = wgsl_u32_const(&module, "PROV_FLAG_SEA") as u8;
        let lake = wgsl_u32_const(&module, "PROV_FLAG_LAKE") as u8;
        let imp = wgsl_u32_const(&module, "PROV_FLAG_IMPASSABLE") as u8;
        assert_eq!(lut[0], sea, "ID 0 は海");
        assert_eq!(lut[1], 0, "陸");
        assert_eq!(lut[2], sea, "海");
        assert_eq!(lut[3], sea | lake, "湖");
        assert_eq!(lut[4], imp, "通行不可 (海扱いしない = 海岸線を引かない)");
    }

    #[test]
    fn uniforms_from_camera() {
        let cam = Camera2D::default();
        let u0 = MapUniforms::new(&cam, egui::vec2(800.0, 800.0), (100, 200), 3, 0, 0, DEFAULT_SEA_COLOR);
        assert_eq!(u0.uv_min[1], 0.0);
        assert_eq!(u0.uv_max[1], 1.0);
        assert_eq!(u0.map_size, [100.0, 200.0]);
        assert_eq!(u0.hovered_prov_id, 3);
        assert_eq!(u0.focused_realm_id, 0);
        assert!((u0.uv_per_px[1] - 1.0 / 800.0).abs() < 1e-7);

        let u2 = MapUniforms::new(&cam, egui::vec2(800.0, 800.0), (100, 200), 3, 0, 2, [0.1, 0.2, 0.3]);
        assert_eq!(u2.focused_realm_id, 2);
        assert_eq!((u0.sea_color, u2.sea_color), (DEFAULT_SEA_COLOR, [0.1, 0.2, 0.3]));
    }

    #[test]
    fn bind_group_bindings_match_wgsl() {
        let (module, _) = parse_and_validate();
        let mut actual: Vec<(u32, String, naga::AddressSpace)> = module
            .global_variables
            .iter()
            .filter_map(|(_, gv)| {
                let b = gv.binding.as_ref()?;
                assert_eq!(b.group, 0);
                Some((b.binding, gv.name.clone().unwrap_or_default(), gv.space))
            })
            .collect();
        actual.sort_by_key(|(b, _, _)| *b);
        let expected = [
            (0, "u", naga::AddressSpace::Uniform),
            (1, "id_tex", naga::AddressSpace::Handle),
            (2, "primary_lut", naga::AddressSpace::Handle),
            (3, "secondary_lut", naga::AddressSpace::Handle),
            (4, "hierarchy_lut", naga::AddressSpace::Handle),
            (5, "flags_lut", naga::AddressSpace::Handle),
        ];
        assert_eq!(actual.len(), expected.len());
        for ((b, name, space), (eb, ename, espace)) in actual.iter().zip(expected) {
            assert_eq!(*b, eb);
            assert_eq!(name, ename);
            assert_eq!(*space, espace);
        }
        // flags_lut のテクスチャ型が texture_2d<u32> であること。
        let (_, flags_gv) = module
            .global_variables
            .iter()
            .find(|(_, gv)| gv.name.as_deref() == Some("flags_lut"))
            .unwrap();
        assert!(matches!(
            module.types[flags_gv.ty].inner,
            naga::TypeInner::Image {
                dim: naga::ImageDimension::D2,
                class: naga::ImageClass::Sampled {
                    kind: naga::ScalarKind::Uint,
                    multi: false,
                },
                ..
            }
        ));
    }

    #[test]
    fn validate_id_texture_dims_checks_bounds_and_grid_len() {
        // 0 寸法
        assert_eq!(validate_id_texture_dims(0, 10, 0, 4096), Err(IdTexValidationError::ZeroDimension));
        assert_eq!(validate_id_texture_dims(10, 0, 0, 4096), Err(IdTexValidationError::ZeroDimension));
        assert_eq!(validate_id_texture_dims(0, 0, 0, 4096), Err(IdTexValidationError::ZeroDimension));

        // ちょうど max_dim (正常)
        assert_eq!(validate_id_texture_dims(4096, 1, 4096, 4096), Ok(()));
        assert_eq!(validate_id_texture_dims(1, 4096, 4096, 4096), Ok(()));

        // +1 超過 (幅・高さそれぞれ)
        assert_eq!(
            validate_id_texture_dims(4097, 1, 4097, 4096),
            Err(IdTexValidationError::Oversized {
                width: 4097,
                height: 1,
                max_dim: 4096,
            })
        );
        assert_eq!(
            validate_id_texture_dims(2048, 4097, 0, 4096),
            Err(IdTexValidationError::Oversized {
                width: 2048,
                height: 4097,
                max_dim: 4096,
            })
        );

        // グリッド長不一致
        assert_eq!(
            validate_id_texture_dims(4, 3, 11, 4096),
            Err(IdTexValidationError::GridLenMismatch {
                expected: Some(12),
                actual: 11,
            })
        );

        // checked_mul オーバーフロー相当 (wasm32 では expected == None、64bit でも GridLenMismatch)
        let huge = validate_id_texture_dims(65536, 65536, 0, u32::MAX);
        assert!(matches!(huge, Err(IdTexValidationError::GridLenMismatch { actual: 0, .. })));
        #[cfg(target_pointer_width = "32")]
        assert_eq!(
            huge,
            Err(IdTexValidationError::GridLenMismatch {
                expected: None,
                actual: 0,
            })
        );
    }
}

// GrandStrategyEngine マップシェーダー。
//
// - 頂点バッファ不要のフルスクリーントライアングル (vertex_index 0..3) で、
//   egui が設定したビューポート (= CentralPanel のマップ領域) 全体を塗る。
// - ID テクスチャと LUT はすべて textureLoad による整数座標参照。
//   サンプラーを一切使わないため、補間・sRGB 変換による ID の破損が構造上起こらない。
// - 境界線の半径は「スクリーン論理ポイント」単位で指定し、uv_per_px で UV へ換算する。
//   (ズームしても線幅が画面上で一定。HiDPI でも論理ポイント基準で一貫する。)

struct Uniforms {
    uv_min: vec2<f32>,          // offset  0
    uv_max: vec2<f32>,          // offset  8
    uv_per_px: vec2<f32>,       // offset 16: 論理ポイント 1 つあたりの UV 幅
    map_size: vec2<f32>,        // offset 24: マップのテクセル数 (幅, 高さ)
    zoom: f32,                  // offset 32
    hovered_prov_id: u32,       // offset 36
    selected_prov_id: u32,      // offset 40
    flags: u32,                 // offset 44: bit0 = レンダーターゲットが sRGB フォーマット
    focused_realm_id: u32,      // offset 48: 陣営選択中に二重輪郭で強調する最上位 RealmId (0 = なし)
    _pad0: u32,                 // offset 52
    _pad1: u32,                 // offset 56
    _pad2: u32,                 // offset 60 → 合計 64 bytes
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var id_tex: texture_2d<u32>;          // R16Uint: ProvinceId
@group(0) @binding(2) var primary_lut: texture_2d<f32>;     // Rgba8Unorm: rgb = 表示色, a = 占領中
@group(0) @binding(3) var secondary_lut: texture_2d<f32>;   // Rgba8Unorm: rgb = 占領国色
@group(0) @binding(4) var hierarchy_lut: texture_2d<u32>;   // Rgba16Uint: state, owner, controller, flags (上位 8 bit は外交マップの包囲網の番号)
@group(0) @binding(5) var flags_lut: texture_2d<u32>;       // R8Uint: ProvinceKind フラグ

const FLAG_SRGB_TARGET: u32 = 1u;
const FLAG_WRAP_X: u32 = 2u;
const FLAG_WRAP_Y: u32 = 4u;
const FLAG_DIPLOMACY: u32 = 8u;       // 外交マップ: 包囲網の枠を描き (hierarchy.w の上位 8 bit が番号)、ステート境を省く

const PROV_FLAG_SEA: u32 = 1u;        // gsg_core::PROVINCE_FLAG_SEA (海・湖・ID 0)
const PROV_FLAG_LAKE: u32 = 2u;       // gsg_core::PROVINCE_FLAG_LAKE (SEA と併用)
const PROV_FLAG_IMPASSABLE: u32 = 4u; // gsg_core::PROVINCE_FLAG_IMPASSABLE

const SEA_DISPLAY_COLOR: vec3<f32> = vec3<f32>(0.680, 0.820, 0.930);
// 湖: 海より明るく緑寄りの水色 (海岸線の処理は海と同じ)。
const LAKE_DISPLAY_COLOR: vec3<f32> = vec3<f32>(0.800, 0.945, 0.975);
// 通行不可: 所有色を暗く沈め、占領斜線と逆向き (x - y) の細い暗灰色の線を重ねる。
const IMPASSABLE_DARKEN: f32 = 0.50;
const IMPASSABLE_TINT: vec3<f32> = vec3<f32>(0.300, 0.290, 0.280);
const IMPASSABLE_HATCH_COLOR: vec3<f32> = vec3<f32>(0.110, 0.105, 0.100);
const BACKGROUND: vec3<f32> = vec3<f32>(0.680, 0.820, 0.930);
const COAST_COLOR: vec3<f32> = vec3<f32>(0.260, 0.390, 0.510);
const COUNTRY_COLOR: vec3<f32> = vec3<f32>(0.150, 0.170, 0.210);
const FRONT_COLOR: vec3<f32> = vec3<f32>(0.680, 0.110, 0.110);
const SELECT_STATE_EDGE_COLOR: vec3<f32> = vec3<f32>(0.950, 0.480, 0.040);
const FOCUS_INNER_COLOR: vec3<f32> = vec3<f32>(1.000, 1.000, 1.000); // 純白 #FFFFFF
const FOCUS_OUTER_COLOR: vec3<f32> = vec3<f32>(0.067, 0.067, 0.067); // 墨黒 #111111

// 外交マップの包囲網の枠: 紫と白の破線 (gsg-app の theme::DIPLO_COALITION と同じ紫)。
const COALITION_COLOR: vec3<f32> = vec3<f32>(0.416, 0.173, 0.569);
const COALITION_GAP_COLOR: vec3<f32> = vec3<f32>(1.000, 1.000, 1.000);
// 枠の太さ (スクリーン論理ポイント)。
const R_COALITION: f32 = 3.2;

// 境界線の基準半径 (スクリーン論理ポイント)。ズームアウト時は細くして潰れを防ぐ。
const R_PROVINCE: f32 = 0.65;

// 占領斜線の目標周期 (スクリーン論理ポイント)。実際の周期はマップテクセル空間の 2 のべき乗に丸める。
const STRIPE_TARGET_PX: f32 = 10.0;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) frag_uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    // (0,0) (2,0) (0,2) の巨大三角形でビューポート全体を覆う。
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var out: VsOut;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.frag_uv = vec2<f32>(x, y);
    return out;
}

fn lut_coord(id: u32) -> vec2<i32> {
    return vec2<i32>(i32(id & 255u), i32(id >> 8u));
}

fn in_map(uv: vec2<f32>) -> bool {
    let ok_x = ((u.flags & FLAG_WRAP_X) != 0u) || (uv.x >= 0.0 && uv.x < 1.0);
    let ok_y = ((u.flags & FLAG_WRAP_Y) != 0u) || (uv.y >= 0.0 && uv.y < 1.0);
    return ok_x && ok_y;
}

fn wrap_uv(uv: vec2<f32>) -> vec2<f32> {
    let wx = select(uv.x, fract(uv.x), (u.flags & FLAG_WRAP_X) != 0u);
    let wy = select(uv.y, fract(uv.y), (u.flags & FLAG_WRAP_Y) != 0u);
    return vec2<f32>(wx, wy);
}

// マップ外は海 (ID 0) 扱い。ループ有効軸は周期折り返しして継ぎ目なく参照する。
fn id_at(uv: vec2<f32>) -> u32 {
    if (!in_map(uv)) {
        return 0u;
    }
    let wuv = wrap_uv(uv);
    let size = vec2<i32>(u.map_size);
    let texel = clamp(vec2<i32>(floor(wuv * u.map_size)), vec2<i32>(0), size - vec2<i32>(1));
    return textureLoad(id_tex, texel, 0).r;
}

fn hier(id: u32) -> vec4<u32> {
    return textureLoad(hierarchy_lut, lut_coord(id), 0);
}

fn prov_flags(id: u32) -> u32 {
    return textureLoad(flags_lut, lut_coord(id), 0).r;
}

fn is_sea_id(id: u32) -> bool {
    return id == 0u || (prov_flags(id) & PROV_FLAG_SEA) != 0u;
}

fn is_focused_realm(pid: u32) -> bool {
    return u.focused_realm_id != 0u && !is_sea_id(pid) && hier(pid).y == u.focused_realm_id;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// LUT 値・定数色はすべて sRGB (ガンマ) 空間。egui-wgpu の既定ターゲット (Bgra8Unorm 等) はそのまま、
// sRGB ターゲットの場合のみリニアへ戻してハードウェアの再エンコードで元の値になるようにする。
fn finish(c: vec3<f32>) -> vec4<f32> {
    var rgb = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    if ((u.flags & FLAG_SRGB_TARGET) != 0u) {
        rgb = srgb_to_linear(rgb);
    }
    return vec4<f32>(rgb, 1.0);
}

fn luma_of(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

fn base_color_for_id(id: u32, stripe: f32, hatch: f32, selected_state_id: u32) -> vec3<f32> {
    if (id == 0u) {
        return SEA_DISPLAY_COLOR;
    }
    let pflags = prov_flags(id);
    var color: vec3<f32>;
    if ((pflags & PROV_FLAG_SEA) != 0u) {
        color = select(SEA_DISPLAY_COLOR, LAKE_DISPLAY_COLOR, (pflags & PROV_FLAG_LAKE) != 0u);
    } else {
        let primary = textureLoad(primary_lut, lut_coord(id), 0);
        color = primary.rgb;
        if (primary.a > 0.5) {
            let occupier = textureLoad(secondary_lut, lut_coord(id), 0).rgb;
            color = mix(primary.rgb, occupier, stripe);
        }
        if ((pflags & PROV_FLAG_IMPASSABLE) != 0u) {
            color = mix(color * IMPASSABLE_DARKEN, IMPASSABLE_TINT, 0.35);
            color = mix(color, IMPASSABLE_HATCH_COLOR, 0.85 * hatch);
        }
    }
    let luma = luma_of(color);
    let bright_t = smoothstep(0.55, 0.82, luma);

    if (id == u.selected_prov_id) {
        // 暗い国は明るく持ち上げ、白っぽい・彩度の低い国は鮮やかなアンバーゴールドへ寄せて視認性を確保。
        let dark_hl = mix(color, vec3<f32>(1.0, 0.96, 0.82), 0.34);
        let light_hl = mix(color, vec3<f32>(0.98, 0.68, 0.12), 0.38);
        color = mix(dark_hl, light_hl, bright_t);
    } else if (selected_state_id != 0u && hier(id).x == selected_state_id) {
        // 所属ステート全体: 暗い国は柔らかく明るく、白っぽい国は淡いゴールドティントで明確に区別。
        let dark_st = mix(color, vec3<f32>(1.0, 0.97, 0.86), 0.17);
        let light_st = mix(color, vec3<f32>(0.96, 0.74, 0.24), 0.24);
        color = mix(dark_st, light_st, bright_t);
    }
    if (id == u.hovered_prov_id && id != u.selected_prov_id) {
        let dark_hv = mix(color, vec3<f32>(1.0), 0.14);
        let light_hv = mix(color, vec3<f32>(0.80, 0.86, 0.94), 0.22);
        color = mix(dark_hv, light_hv, bright_t);
    }
    return color;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = mix(u.uv_min, u.uv_max, in.frag_uv);

    // ---- 占領斜線の係数 (uniform のみから算出: 分岐前に計算し微分関数も不要) ----
    // マップテクセル座標 (x + y) を基準にするので、パンしても縞はマップに張り付いたまま動かない。
    let texels_per_px = u.uv_per_px * u.map_size;
    let period = exp2(round(log2(max(STRIPE_TARGET_PX * texels_per_px.x, 1.0e-4))));
    let p = uv * u.map_size;
    let s = (p.x + p.y) / period;
    let tri = abs(fract(s) - 0.5) * 2.0;                              // 0..1 の三角波
    let aa = (texels_per_px.x + texels_per_px.y) / period;             // 1px 相当の幅
    let stripe = smoothstep(0.5 - aa, 0.5 + aa, tri);
    // 通行不可の斜線: 占領斜線と逆向き (x - y)、デューティ 25% の細線で区別する。
    let tri2 = abs(fract((p.x - p.y) / period) - 0.5) * 2.0;
    let hatch = smoothstep(0.75 - aa, 0.75 + aa, tri2);

    if (!in_map(uv)) {
        return finish(BACKGROUND);
    }

    let id = id_at(uv);
    let h = hier(id);
    let is_sea = is_sea_id(id);
    let selected_state_id = select(0u, hier(u.selected_prov_id).x, u.selected_prov_id != 0u);

    // 縮小表示時の海岸線ジャギーを抑えるため、4点回転グリッド (RGSS) でベース色をサブピクセル平均する。
    let rgss = array<vec2<f32>, 4>(
        vec2<f32>(-0.375, -0.125),
        vec2<f32>( 0.125, -0.375),
        vec2<f32>( 0.375,  0.125),
        vec2<f32>(-0.125,  0.375),
    );
    var color = vec3<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let sid = id_at(uv + rgss[i] * u.uv_per_px);
        color += base_color_for_id(sid, stripe, hatch, selected_state_id);
    }
    color *= 0.25;

    // ---- 境界線 (ズーム適応半径 + カバレッジによる滑らかなアンチエイリアス) ----
    let d = 0.70710678;
    var dirs8 = array<vec2<f32>, 8>(
        vec2<f32>(1.0, 0.0), vec2<f32>(-1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(0.0, -1.0),
        vec2<f32>(d, d), vec2<f32>(-d, d), vec2<f32>(d, -d), vec2<f32>(-d, -d),
    );

    let tpp = max(texels_per_px.x, texels_per_px.y);
    let detail_t = smoothstep(4.5, 1.0, tpp);
    let r_coast = mix(0.65, 1.25, detail_t);
    let r_country = mix(0.65, 1.60, detail_t);
    let r_sel = mix(1.05, 1.65, detail_t);
    let r_state = mix(0.90, 1.25, detail_t);

    // 海岸線: 8方向の海/陸クロス割合から滑らかな線幅を算出 (二値の太い縁取り・小島潰れを防止)。
    // 外交マップで輪郭を調べる画素を絞るのに、隣の県が近くにあるかも覚えておく。
    var near_border = false;
    var coast_hits = 0.0;
    for (var i = 0; i < 8; i++) {
        let n = id_at(uv + dirs8[i] * (r_coast * u.uv_per_px));
        near_border = near_border || n != id;
        if (is_sea != is_sea_id(n)) {
            coast_hits += 1.0;
        }
    }
    let coast_frac = coast_hits / 8.0;
    // 陸地側をメインに引き、海側はごく薄い馴染ませに留めることで狭い海峡(瀬戸内海等)を潰さない。
    let coast_alpha = select(
        mix(0.42, 0.72, detail_t) * smoothstep(0.05, 0.45, coast_frac),
        mix(0.16, 0.35, detail_t) * smoothstep(0.10, 0.55, coast_frac),
        is_sea,
    );

    var country_hits = 0.0;
    var front_hits = 0.0;
    // 通行不可は controller を持たないので、隣接との controller 差を前線 (占領境界) として描かない。
    let impassable = (prov_flags(id) & PROV_FLAG_IMPASSABLE) != 0u;
    for (var i = 0; i < 8; i++) {
        let n = id_at(uv + dirs8[i] * (r_country * u.uv_per_px));
        near_border = near_border || n != id;
        if (n != id && !is_sea && !is_sea_id(n)) {
            let hn = hier(n);
            if (hn.y != h.y) {
                country_hits += 1.0;
            } else if (hn.z != h.z && !impassable && (prov_flags(n) & PROV_FLAG_IMPASSABLE) == 0u) {
                front_hits += 1.0;
            }
        }
    }

    var sel_hits = 0.0;
    var sel_state_hits = 0.0;
    let selected = id != 0u && id == u.selected_prov_id;
    let in_selected_state = !is_sea && selected_state_id != 0u && h.x == selected_state_id;
    if (selected || in_selected_state) {
        for (var i = 0; i < 8; i++) {
            let n = id_at(uv + dirs8[i] * (r_sel * u.uv_per_px));
            if (n != id) {
                if (selected) {
                    sel_hits += 1.0;
                }
                if (in_selected_state && (is_sea_id(n) || hier(n).x != selected_state_id)) {
                    sel_state_hits += 1.0;
                }
            }
        }
    }

    // 遠景では国境線を細く・やや控えめにし、小国密集地帯(欧州・バルカン・中米等)が黒く潰れるのを防ぐ。
    let country_alpha = mix(0.56, 0.88, detail_t) * smoothstep(0.05, 0.42, country_hits / 8.0);
    let front_alpha = mix(0.65, 0.88, detail_t) * smoothstep(0.05, 0.38, front_hits / 8.0);
    let sel_state_alpha = 0.90 * smoothstep(0.05, 0.35, sel_state_hits / 8.0);
    let sel_alpha = 0.95 * smoothstep(0.05, 0.35, sel_hits / 8.0);

    // 包囲網の枠: 同じ番号の県の集まりの内側に引く。フラグのないモードでは何も調べない。
    var coalition_alpha = 0.0;
    if ((u.flags & FLAG_DIPLOMACY) != 0u) {
        let mark = h.w >> 8u;
        if (mark != 0u) {
            var hits = 0.0;
            for (var i = 0; i < 8; i++) {
                let n = id_at(uv + dirs8[i] * (R_COALITION * u.uv_per_px));
                if (n != id && (hier(n).w >> 8u) != mark) {
                    hits += 1.0;
                }
            }
            coalition_alpha = 0.96 * smoothstep(0.02, 0.20, hits / 8.0);
        }
    }

    var focus_white_alpha = 0.0;
    var focus_black_alpha = 0.0;
    if (u.focused_realm_id != 0u && (near_border || (u.flags & FLAG_DIPLOMACY) == 0u)) {
        // 同じ県の中では結果が変わらないので、ID だけを比べて LUT の参照を省く。
        let in_focus = is_focused_realm(id);
        let r_focus_in = mix(1.35, 1.85, detail_t);
        let r_focus_out = mix(1.50, 2.05, detail_t);
        if (in_focus) {
            var far_hits = 0.0;
            for (var i = 0; i < 8; i++) {
                let n = id_at(uv + dirs8[i] * (r_focus_in * u.uv_per_px));
                if (n != id && !is_focused_realm(n)) {
                    far_hits += 1.0;
                }
            }
            var near_hits = 0.0;
            for (var i = 0; i < 4; i++) {
                let n = id_at(uv + dirs8[i] * (0.5 * r_focus_in * u.uv_per_px));
                if (n != id && !is_focused_realm(n)) {
                    near_hits += 1.0;
                }
            }
            let frac = max(far_hits / 8.0, near_hits / 4.0);
            focus_white_alpha = 0.96 * smoothstep(0.05, 0.32, frac);
        } else {
            var far_hits = 0.0;
            for (var i = 0; i < 8; i++) {
                let n = id_at(uv + dirs8[i] * (r_focus_out * u.uv_per_px));
                if (n != id && is_focused_realm(n)) {
                    far_hits += 1.0;
                }
            }
            var near_hits = 0.0;
            for (var i = 0; i < 4; i++) {
                let n = id_at(uv + dirs8[i] * (0.5 * r_focus_out * u.uv_per_px));
                if (n != id && is_focused_realm(n)) {
                    near_hits += 1.0;
                }
            }
            let frac = max(far_hits / 8.0, near_hits / 4.0);
            focus_black_alpha = 0.96 * smoothstep(0.05, 0.32, frac);
        }
    }

    var state_hits = 0.0;
    var prov_hits = 0.0;
    if (!is_sea) {
        // ステート境は 8 方向サンプルで斜め境界も途切れずくっきり描く。外交マップでは関係の色を優先して省く。
        if ((u.flags & FLAG_DIPLOMACY) == 0u) {
            for (var i = 0; i < 8; i++) {
                let n = id_at(uv + dirs8[i] * (r_state * u.uv_per_px));
                if (n != id && !is_sea_id(n) && hier(n).x != h.x) {
                    state_hits += 1.0;
                }
            }
        }
        for (var i = 0; i < 4; i++) {
            let n = id_at(uv + dirs8[i] * (R_PROVINCE * u.uv_per_px));
            if (n != id && !is_sea_id(n)) {
                prov_hits += 1.0;
            }
        }
    }

    // 輝度適応のステート境色: 暗い国(濃紺・深緑)ではやや明るく、明るい/白い国では濃くして全域で視認性を確保。
    let base_luma = luma_of(color);
    let state_line_dark_bg = mix(color, vec3<f32>(0.76, 0.82, 0.90), 0.45);
    let state_line_light_bg = mix(color * 0.42, vec3<f32>(0.18, 0.20, 0.24), 0.55);
    let state_line_color = mix(state_line_dark_bg, state_line_light_bg, smoothstep(0.16, 0.30, base_luma));

    // 選択プロヴィンス輪郭色: 暗い国は鮮やかなゴールド、白っぽい国は濃いクリムゾンオレンジでコントラスト確保。
    let sel_prov_edge_color = mix(
        vec3<f32>(1.000, 0.840, 0.120),
        vec3<f32>(0.820, 0.220, 0.040),
        smoothstep(0.55, 0.80, base_luma),
    );

    // ズーム段階 (LOD) を「画面 1pt あたりのマップテクセル数 (tpp)」で制御することで、
    // 日本地図 (2048px) でも世界地図 (5632px) でも解像度に依存せず段階的に境界線が出現する:
    //   1. 遠景 (tpp >= 3.2): 国境・海岸線のみ (ステート/プロヴィンス境は非表示)
    //   2. 中景 (tpp 3.2 -> 1.4): ステート境が滑らかにフェードイン
    //   3. 近景 (tpp 1.3 -> 0.55): プロヴィンス境が滑らかにフェードイン
    let state_lod = smoothstep(3.2, 1.4, tpp);
    let prov_lod_base = smoothstep(1.3, 0.55, tpp);
    let prov_lod = select(prov_lod_base, max(prov_lod_base, 0.45 * state_lod), in_selected_state);

    let prov_alpha = 0.42 * prov_lod * smoothstep(0.0, 0.5, prov_hits / 4.0);
    let state_alpha = 0.78 * state_lod * smoothstep(0.05, 0.35, state_hits / 8.0);

    color = mix(color, color * 0.45, prov_alpha);
    color = mix(color, state_line_color, state_alpha);
    color = mix(color, FRONT_COLOR, front_alpha);
    color = mix(color, COUNTRY_COLOR, country_alpha);
    color = mix(color, COAST_COLOR, coast_alpha);
    color = mix(color, SELECT_STATE_EDGE_COLOR, sel_state_alpha);
    color = mix(color, sel_prov_edge_color, sel_alpha);
    let coalition_dash = smoothstep(0.45 - aa, 0.45 + aa, tri2);
    color = mix(color, mix(COALITION_GAP_COLOR, COALITION_COLOR, coalition_dash), coalition_alpha);
    color = mix(color, FOCUS_OUTER_COLOR, focus_black_alpha);
    color = mix(color, FOCUS_INNER_COLOR, focus_white_alpha);

    return finish(color);
}

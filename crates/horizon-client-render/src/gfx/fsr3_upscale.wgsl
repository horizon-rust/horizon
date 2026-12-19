// Built-in temporal upscaler adapted from AMD FidelityFX SDK v1.1.4 (FSR 3.1.4)
// (`sdk/src/components/fsr3upscaler`, MIT License).
//
// Copyright (c) 2024 Advanced Micro Devices, Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

struct Fsr3Uniform {
    // Current unjittered clip space to previous unjittered clip space.
    reproject: mat4x4<f32>,
    // xy: jitter in rendered pixels (Y down), zw: 1 / render_size.
    jitter_and_inv_render: vec4<f32>,
    // xy: render_size (f32), zw: output_size (f32).
    render_and_output_size: vec4<f32>,
    // x: rcas sharpness (0..1), y: reset (1.0 or 0.0), z: linear_light (1.0 or 0.0), w: has_object_motion (1.0 or 0.0).
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Fsr3Uniform;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var input_color: texture_2d<f32>;
@group(0) @binding(3) var input_depth: texture_depth_2d;
@group(0) @binding(4) var object_motion_tex: texture_2d<f32>;
@group(0) @binding(5) var prev_history: texture_2d<f32>;
@group(0) @binding(6) var prev_luma: texture_2d<f32>;

@group(1) @binding(0) var out_prepared: texture_storage_2d<rgba16float, write>;
@group(1) @binding(1) var out_motion: texture_storage_2d<rgba16float, write>;
@group(1) @binding(2) var out_lock: texture_storage_2d<rgba16float, write>;
@group(1) @binding(3) var out_history: texture_storage_2d<rgba16float, write>;
@group(1) @binding(4) var out_luma: texture_storage_2d<rgba16float, write>;
@group(1) @binding(5) var out_rcas: texture_storage_2d<rgba16float, write>;

// Readable views for later passes (bound in group(0) bindings 7..10).
@group(0) @binding(7) var prepared_tex: texture_2d<f32>;
@group(0) @binding(8) var dilated_motion_tex: texture_2d<f32>;
@group(0) @binding(9) var lock_status_tex: texture_2d<f32>;
@group(0) @binding(10) var accum_tex: texture_2d<f32>;

fn safe_nonneg(c: vec3<f32>) -> vec3<f32> {
    let r = select(c.x, 0.0, !(c.x >= 0.0 && c.x <= 65504.0));
    let g = select(c.y, 0.0, !(c.y >= 0.0 && c.y <= 65504.0));
    let b = select(c.z, 0.0, !(c.z >= 0.0 && c.z <= 65504.0));
    return vec3<f32>(r, g, b);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let s = safe_nonneg(c);
    if u.params.z > 0.5 {
        return s;
    }
    return pow(s, vec3<f32>(2.2));
}

fn from_linear(c: vec3<f32>) -> vec3<f32> {
    let s = safe_nonneg(c);
    if u.params.z > 0.5 {
        return s;
    }
    return pow(s, vec3<f32>(1.0 / 2.2));
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Reversible Karis/Reinhard tone compression for unbounded HDR accumulation.
fn tonemap_hdr(c: vec3<f32>) -> vec3<f32> {
    let peak = max(max(c.x, c.y), c.z);
    return c / (1.0 + peak);
}

fn inv_tonemap_hdr(c: vec3<f32>) -> vec3<f32> {
    let peak = min(max(max(c.x, c.y), c.z), 0.9999);
    return c / (1.0 - peak);
}

fn rgb_to_ycocg(c: vec3<f32>) -> vec3<f32> {
    let co = c.x - c.z;
    let tmp = c.z + co * 0.5;
    let cg = c.y - tmp;
    let y = tmp + cg * 0.5;
    return vec3<f32>(y, co, cg);
}

fn ycocg_to_rgb(c: vec3<f32>) -> vec3<f32> {
    let tmp = c.x - c.z * 0.5;
    let g = c.z + tmp;
    let b = tmp - c.y * 0.5;
    let r = b + c.y;
    return vec3<f32>(r, g, b);
}

fn lanczos2_weight(d: f32) -> f32 {
    let x = abs(d);
    if x < 1e-4 {
        return 1.0;
    }
    if x >= 2.0 {
        return 0.0;
    }
    let pi = 3.14159265;
    let px = pi * x;
    let px2 = px * 0.5;
    return (sin(px) / px) * (sin(px2) / px2);
}

fn camera_motion_uv(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let unjittered_uv = uv - u.jitter_and_inv_render.xy * u.jitter_and_inv_render.zw;
    let clip_xy = vec2<f32>(unjittered_uv.x * 2.0 - 1.0, 1.0 - unjittered_uv.y * 2.0);
    let prev_clip = u.reproject * vec4<f32>(clip_xy, depth, 1.0);
    if prev_clip.w <= 1e-6 {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    let prev_ndc = prev_clip.xy / prev_clip.w;
    let prev_uv = vec2<f32>(prev_ndc.x * 0.5 + 0.5, 0.5 - prev_ndc.y * 0.5);
    return vec3<f32>(prev_uv - unjittered_uv, 1.0);
}

// Pass 1: Prepare linear HDR colour + Karis luma and dilate motion via 3x3 reversed-Z
// closest-depth search (`render_size`).
@compute @workgroup_size(8, 8, 1)
fn cs_prepare(@builtin(global_invocation_id) gid: vec3<u32>) {
    let rw = i32(u.render_and_output_size.x);
    let rh = i32(u.render_and_output_size.y);
    let px = i32(gid.x);
    let py = i32(gid.y);
    if px >= rw || py >= rh {
        return;
    }

    let c = to_linear(textureLoad(input_color, vec2<i32>(px, py), 0).rgb);
    let lum = luma(c);
    textureStore(out_prepared, vec2<i32>(px, py), vec4<f32>(c, lum));

    // Reversed-Z: larger depth value is closer to the camera.
    var best_depth = -1.0;
    var best_coord = vec2<i32>(px, py);
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let sx = clamp(px + dx, 0, rw - 1);
            let sy = clamp(py + dy, 0, rh - 1);
            let d = textureLoad(input_depth, vec2<i32>(sx, sy), 0);
            if d > best_depth {
                best_depth = d;
                best_coord = vec2<i32>(sx, sy);
            }
        }
    }

    let uv = (vec2<f32>(f32(best_coord.x), f32(best_coord.y)) + 0.5) * u.jitter_and_inv_render.zw;
    let cam_mv = camera_motion_uv(uv, max(best_depth, 0.0));
    var mv = cam_mv.xy;
    var valid = cam_mv.z;
    if u.params.w > 0.5 {
        let obj = textureLoad(object_motion_tex, best_coord, 0);
        if obj.w > 0.5 {
            mv = obj.xy;
            valid = 1.0;
        }
    }
    textureStore(out_motion, vec2<i32>(px, py), vec4<f32>(mv, max(best_depth, 0.0), valid));
}

// Pass 2: Compute disocclusion & luma-stability lock mask (`render_size`).
@compute @workgroup_size(8, 8, 1)
fn cs_luma_lock(@builtin(global_invocation_id) gid: vec3<u32>) {
    let rw = i32(u.render_and_output_size.x);
    let rh = i32(u.render_and_output_size.y);
    let px = i32(gid.x);
    let py = i32(gid.y);
    if px >= rw || py >= rh {
        return;
    }

    let coord = vec2<i32>(px, py);
    let curr_lum = textureLoad(prepared_tex, coord, 0).w;
    let motion_data = textureLoad(dilated_motion_tex, coord, 0);
    let mv = motion_data.xy;
    let motion_valid = motion_data.w > 0.5;
    let uv = (vec2<f32>(f32(px), f32(py)) + 0.5) * u.jitter_and_inv_render.zw;
    let prev_uv = uv + mv;

    let in_bounds = prev_uv.x >= 0.0 && prev_uv.x <= 1.0 && prev_uv.y >= 0.0 && prev_uv.y <= 1.0;
    if u.params.y > 0.5 || !motion_valid || !in_bounds {
        textureStore(out_lock, coord, vec4<f32>(0.0, 1.0, 0.0, 1.0));
        return;
    }

    let hist_lum = textureSampleLevel(prev_luma, linear_sampler, prev_uv, 0.0).x;
    let lum_diff = abs(curr_lum - hist_lum) / max(max(curr_lum, hist_lum), 0.05);
    let disocclusion = clamp(lum_diff * 1.5, 0.0, 1.0);
    let speed_px = length(mv * u.render_and_output_size.xy);
    let lock_weight = clamp((1.0 - disocclusion) * exp(-speed_px * 0.15), 0.0, 1.0);
    textureStore(out_lock, coord, vec4<f32>(lock_weight, disocclusion, 0.0, 1.0));
}

// Pass 3: Temporal accumulation + Lanczos2 spatial reconstruction + YCoCg variance clamp (`output_size`).
@compute @workgroup_size(8, 8, 1)
fn cs_accumulate(@builtin(global_invocation_id) gid: vec3<u32>) {
    let ow = i32(u.render_and_output_size.z);
    let oh = i32(u.render_and_output_size.w);
    let ox = i32(gid.x);
    let oy = i32(gid.y);
    if ox >= ow || oy >= oh {
        return;
    }

    let rw = i32(u.render_and_output_size.x);
    let rh = i32(u.render_and_output_size.y);
    let out_uv = (vec2<f32>(f32(ox), f32(oy)) + 0.5) / u.render_and_output_size.zw;

    // Map output pixel to jittered render-pixel space.
    let render_pos = out_uv * u.render_and_output_size.xy - 0.5 + u.jitter_and_inv_render.xy;
    let base_rx = i32(floor(render_pos.x + 0.5));
    let base_ry = i32(floor(render_pos.y + 0.5));

    // Accumulate 3x3 neighbourhood statistics (YCoCg tone-mapped) + Lanczos2 current sample.
    var m1 = vec3<f32>(0.0);
    var m2 = vec3<f32>(0.0);
    var tm_min = vec3<f32>(1e30);
    var tm_max = vec3<f32>(-1e30);
    var lanczos_sum = vec3<f32>(0.0);
    var lanczos_w = 0.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let sx = clamp(base_rx + dx, 0, rw - 1);
            let sy = clamp(base_ry + dy, 0, rh - 1);
            let lin = textureLoad(prepared_tex, vec2<i32>(sx, sy), 0).rgb;
            let tm = tonemap_hdr(lin);
            let ycc = rgb_to_ycocg(tm);
            m1 = m1 + ycc;
            m2 = m2 + ycc * ycc;
            tm_min = min(tm_min, tm);
            tm_max = max(tm_max, tm);

            let dist_x = f32(sx) - render_pos.x;
            let dist_y = f32(sy) - render_pos.y;
            let w = lanczos2_weight(dist_x) * lanczos2_weight(dist_y);
            lanczos_sum = lanczos_sum + tm * w;
            lanczos_w = lanczos_w + w;
        }
    }

    let mean = m1 / 9.0;
    let variance = max(m2 / 9.0 - mean * mean, vec3<f32>(0.0));
    let stddev = sqrt(variance);
    let curr_center = clamp(lanczos_sum / max(lanczos_w, 1e-5), tm_min, tm_max);

    let r_coord = vec2<i32>(clamp(base_rx, 0, rw - 1), clamp(base_ry, 0, rh - 1));
    let motion_data = textureLoad(dilated_motion_tex, r_coord, 0);
    let mv = motion_data.xy;
    let motion_valid = motion_data.w > 0.5;
    let lock_info = textureLoad(lock_status_tex, r_coord, 0).xy;
    let lock_w = lock_info.x;
    let disocc = lock_info.y;

    let prev_uv = out_uv + mv;
    let in_bounds = prev_uv.x >= 0.0 && prev_uv.x <= 1.0 && prev_uv.y >= 0.0 && prev_uv.y <= 1.0;

    var final_lin = inv_tonemap_hdr(curr_center);
    if u.params.y <= 0.5 && motion_valid && in_bounds {
        let hist_lin = safe_nonneg(textureSampleLevel(prev_history, linear_sampler, prev_uv, 0.0).rgb);
        let hist_ycc = rgb_to_ycocg(tonemap_hdr(hist_lin));

        let gamma = mix(1.25, 0.75, disocc);
        let box_min = mean - stddev * gamma;
        let box_max = mean + stddev * gamma;
        let clamped_hist_tm = ycocg_to_rgb(clamp(hist_ycc, box_min, box_max));

        let hist_weight = mix(0.88, 0.94, lock_w) * (1.0 - disocc * 0.65);
        let blended_tm = mix(curr_center, clamped_hist_tm, clamp(hist_weight, 0.0, 0.95));
        final_lin = inv_tonemap_hdr(blended_tm);
    }

    final_lin = safe_nonneg(final_lin);
    let out_coord = vec2<i32>(ox, oy);
    textureStore(out_history, out_coord, vec4<f32>(final_lin, 1.0));
    textureStore(out_luma, out_coord, vec4<f32>(luma(final_lin), 0.0, 0.0, 1.0));
}

// Pass 4: FidelityFX Robust Contrast Adaptive Sharpening (RCAS) (`output_size`).
// Eases off smoothly on HDR highlights > 1.0 and re-encodes gamma 2.2 when `!linear_light`.
@compute @workgroup_size(8, 8, 1)
fn cs_rcas(@builtin(global_invocation_id) gid: vec3<u32>) {
    let ow = i32(u.render_and_output_size.z);
    let oh = i32(u.render_and_output_size.w);
    let ox = i32(gid.x);
    let oy = i32(gid.y);
    if ox >= ow || oy >= oh {
        return;
    }

    let coord = vec2<i32>(ox, oy);
    let e = safe_nonneg(textureLoad(accum_tex, coord, 0).rgb);
    let sharpness = clamp(u.params.x, 0.0, 1.0);
    if sharpness <= 1e-4 {
        textureStore(out_rcas, coord, vec4<f32>(from_linear(e), 1.0));
        return;
    }

    let n = safe_nonneg(textureLoad(accum_tex, vec2<i32>(ox, max(oy - 1, 0)), 0).rgb);
    let s = safe_nonneg(textureLoad(accum_tex, vec2<i32>(ox, min(oy + 1, oh - 1)), 0).rgb);
    let w = safe_nonneg(textureLoad(accum_tex, vec2<i32>(max(ox - 1, 0), oy), 0).rgb);
    let r = safe_nonneg(textureLoad(accum_tex, vec2<i32>(min(ox + 1, ow - 1), oy), 0).rgb);

    // Work in tone-compressed space so HDR highlights > 1.0 ease off smoothly without ringing.
    let et = tonemap_hdr(e);
    let nt = tonemap_hdr(n);
    let st = tonemap_hdr(s);
    let wt = tonemap_hdr(w);
    let rt = tonemap_hdr(r);

    let min_n = min(min(nt, st), min(wt, rt));
    let max_n = max(max(nt, st), max(wt, rt));
    let min_all = min(min_n, et);
    let max_all = max(max_n, et);

    let lobe_max = min(min_all / max(max_all, vec3<f32>(1e-4)), (1.0 - max_all) / max(1.0 - min_all, vec3<f32>(1e-4)));
    let weight_rgb = clamp(-lobe_max * (0.25 * sharpness), vec3<f32>(-0.1875), vec3<f32>(0.0));
    let weight = min(min(weight_rgb.x, weight_rgb.y), weight_rgb.z);

    let sharpened_tm = (et + (nt + st + wt + rt) * weight) / (1.0 + 4.0 * weight);
    let sharpened_lin = safe_nonneg(inv_tonemap_hdr(sharpened_tm));
    textureStore(out_rcas, coord, vec4<f32>(from_linear(sharpened_lin), 1.0));
}

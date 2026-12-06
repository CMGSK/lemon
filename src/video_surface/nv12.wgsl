// Samples an NV12 frame and converts it to RGB with BT.601 limited range, the
// matrix libyuv's NV12ToARGB uses, so the surface matches the CPU path.

@group(0) @binding(0) var luma: texture_2d<f32>;
@group(0) @binding(1) var chroma: texture_2d<f32>;
@group(0) @binding(2) var linear: sampler;

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle covering the viewport.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Varyings {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Varyings;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4<f32> {
    let y = (textureSample(luma, linear, in.uv).r - 16.0 / 255.0) * 1.164383;
    let c = textureSample(chroma, linear, in.uv).rg - vec2<f32>(0.5);
    let rgb = vec3<f32>(
        y + 1.596027 * c.y,
        y - 0.391762 * c.x - 0.812968 * c.y,
        y + 2.017232 * c.x,
    );
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

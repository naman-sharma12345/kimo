// Packed RGB throughout. Each pass writes one pixel per invocation. The
// vertical pass adds its tinted component to the persistent frame sum.
struct Pass {
    width: u32,
    height: u32,
    radius: u32,
    vertical: u32,
    tint_weight: vec4<f32>,
}
@group(0) @binding(0) var<storage, read> src: array<f32>;
@group(0) @binding(1) var<storage, read> taps: array<f32>;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;
@group(0) @binding(3) var<uniform> info: Pass;

@compute @workgroup_size(16, 8)
fn convolve(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= info.width || gid.y >= info.height { return; }
    let p = vec2<i32>(gid.xy);
    let upper = vec2<i32>(i32(info.width) - 1, i32(info.height) - 1);
    let axis = select(vec2<i32>(1,0), vec2<i32>(0,1), info.vertical != 0u);
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i <= info.radius * 2u; i++) {
        let q = clamp(p + axis * (i32(i) - i32(info.radius)), vec2<i32>(0), upper);
        let j = 3u * (u32(q.y) * info.width + u32(q.x));
        sum += vec3<f32>(src[j], src[j+1u], src[j+2u]) * taps[i];
    }
    let j = 3u * (gid.y * info.width + gid.x);
    if info.vertical != 0u {
        sum = vec3<f32>(dst[j], dst[j+1u], dst[j+2u])
            + sum * info.tint_weight.w * info.tint_weight.xyz;
    }
    dst[j] = sum.x;
    dst[j+1u] = sum.y;
    dst[j+2u] = sum.z;
}

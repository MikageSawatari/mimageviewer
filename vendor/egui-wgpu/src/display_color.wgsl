struct Transform {
    m1: array<vec4f, 3>,
    m2: array<vec4f, 3>,
    normal: vec4f,
};
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> transform: Transform;
override TARGET_SRGB: bool = false;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let positions = array<vec2f, 3>(vec2f(-1.0, -3.0), vec2f(-1.0, 1.0), vec2f(3.0, 1.0));
    return vec4f(positions[i], 0.0, 1.0);
}

fn decode(c: vec3f) -> vec3f {
    return select(pow((max(c, vec3f(0.0)) + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}
fn encode(c: vec3f) -> vec3f {
    return select(1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
}

@fragment
fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = textureLoad(source, vec2i(position.xy), 0);
    // Egui also uses alpha-zero RGB as additive light; preserve that color.
    let alpha_scale = select(1.0, pixel.a, pixel.a > 0.0);
    let linear = decode(pixel.rgb / alpha_scale);
    var rows = transform.m2;
    if dot(linear, transform.normal.xyz) >= 0.0 {
        rows = transform.m1;
    }
    let simulated = clamp(vec3f(dot(rows[0].xyz, linear), dot(rows[1].xyz, linear), dot(rows[2].xyz, linear)), vec3f(0.0), vec3f(1.0));
    let premultiplied = alpha_scale * encode(simulated);
    if TARGET_SRGB {
        // Hardware encoding must produce p', not a * E(F(D(p/a))) encoded twice.
        return vec4f(decode(premultiplied), pixel.a);
    }
    return vec4f(premultiplied, pixel.a);
}

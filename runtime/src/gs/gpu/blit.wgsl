struct Blit {
    width: u32,
    height: u32,
    current: u32,
    previous: u32,
    blend: u32,
    out_width: u32,
    out_height: u32,
    options: u32,
    overlay_width: u32,
    overlay_height: u32,
}

@group(0) @binding(0) var<storage, read> pixels: array<u32>;
@group(0) @binding(1) var<uniform> blit: Blit;
@group(0) @binding(2) var<storage, read> overlay: array<u32>;
// MetalFX's output, the size of the picture area (a 1x1 stand-in without MetalFX).
@group(0) @binding(3) var upscaled: texture_2d<f32>;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VertexOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VertexOut;
    o.position = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}

fn texel(base: u32, x: i32, y: i32) -> vec4<f32> {
    let cx = u32(clamp(x, 0, i32(blit.width) - 1));
    let cy = u32(clamp(y, 0, i32(blit.height) - 1));
    return unpack4x8unorm(pixels[base + cy * blit.width + cx]);
}

fn sample(base: u32, uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(f32(blit.width), f32(blit.height));
    let scale = max(floor(vec2<f32>(f32(blit.out_width), f32(blit.out_height)) / size), vec2<f32>(1.0));
    let t = uv * size;
    let d = fract(t) - 0.5;
    let region = 0.5 - 0.5 / scale;
    let p = floor(t) + (d - clamp(d, -region, region)) * scale;
    let origin = floor(p);
    let f = p - origin;
    let x = i32(origin.x);
    let y = i32(origin.y);
    let top = mix(texel(base, x, y), texel(base, x + 1, y), f.x);
    let bottom = mix(texel(base, x, y + 1), texel(base, x + 1, y + 1), f.x);
    return mix(top, bottom, f.y);
}

fn scene(uv: vec2<f32>) -> vec3<f32> {
    var c = sample(blit.current, uv).rgb;
    if (blit.blend != 0u) { c = (c + sample(blit.previous, uv).rgb) * 0.5; }
    return c;
}

fn luma(c: vec3<f32>) -> f32 { return dot(c, vec3<f32>(0.299, 0.587, 0.114)); }

fn edge_aa(uv: vec2<f32>, center: vec3<f32>) -> vec3<f32> {
    // Fast approximate edge AA, evaluated in image space. Flat regions return
    // unchanged, while edge direction controls subpixel reconstruction.
    let texel_step = 1.0 / vec2<f32>(f32(blit.width), f32(blit.height));
    let nw = luma(scene(uv + texel_step * vec2<f32>(-1.0, -1.0)));
    let ne = luma(scene(uv + texel_step * vec2<f32>(1.0, -1.0)));
    let sw = luma(scene(uv + texel_step * vec2<f32>(-1.0, 1.0)));
    let se = luma(scene(uv + texel_step * vec2<f32>(1.0, 1.0)));
    let m = luma(center);
    let low = min(m, min(min(nw, ne), min(sw, se)));
    let high = max(m, max(max(nw, ne), max(sw, se)));
    if (high - low < max(0.0312, high * 0.125)) { return center; }
    var direction = vec2<f32>(-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    let reduce = max((nw + ne + sw + se) * 0.03125, 0.0078125);
    direction = clamp(direction / (min(abs(direction.x), abs(direction.y)) + reduce), vec2<f32>(-8.0), vec2<f32>(8.0)) * texel_step;
    let a = 0.5 * (scene(uv - direction / 6.0) + scene(uv + direction / 6.0));
    let b = a * 0.5 + 0.25 * (scene(uv - direction * 0.5) + scene(uv + direction * 0.5));
    let lb = luma(b);
    return select(b, a, lb < low || lb > high);
}

fn picture(uv: vec2<f32>) -> vec3<f32> {
    var c = scene(uv);
    if ((blit.options & 1u) != 0u) { c = edge_aa(uv, c); }
    return c;
}

fn with_overlay(uv: vec2<f32>, picture: vec3<f32>) -> vec4<f32> {
    var c = picture;
    if (blit.overlay_width != 0u) {
        let ox = min(u32(uv.x * f32(blit.overlay_width)), blit.overlay_width - 1u);
        let oy = min(u32(uv.y * f32(blit.overlay_height)), blit.overlay_height - 1u);
        let o = unpack4x8unorm(overlay[oy * blit.overlay_width + ox]);
        c = mix(c, o.rgb, o.a);
    }
    return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// The picture scaled to the window.
@fragment
fn fs(in: VertexOut) -> @location(0) vec4<f32> {
    return with_overlay(in.uv, picture(in.uv));
}

// MetalFX's input: the picture at the GS resolution, one fragment per pixel (out_width/out_height are the
// source size, so sample() reads whole texels), without the overlay.
@fragment
fn fs_scene(in: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(clamp(picture(in.uv), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// MetalFX's output, one texel per pixel of the picture area, under the overlay.
@fragment
fn fs_upscaled(in: VertexOut) -> @location(0) vec4<f32> {
    let size = textureDimensions(upscaled);
    let p = min(vec2<u32>(in.uv * vec2<f32>(size)), size - 1u);
    return with_overlay(in.uv, textureLoad(upscaled, p, 0).rgb);
}

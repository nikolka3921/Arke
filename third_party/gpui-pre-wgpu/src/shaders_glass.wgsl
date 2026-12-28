// Arke: panes of glass (`gpui::Glass`). A module of its own: its passes read their numbers from one
// uniform (`gpui::GlassParams`) and the frame's colors from a copy. `glass.hlsl` in
// gpui-pre-windows is its counterpart; keep the two in step.
//
// The frame's colors are premultiplied in every alpha mode, and so are the copies.

struct GlassParams {
    shape: vec4<f32>,
    corner_radii: vec4<f32>,
    target_rect: vec4<f32>,
    region: vec4<f32>,
    tint: vec4<f32>,
    rim: vec4<f32>,
    shadow: vec4<f32>,
    frame_size: vec2<f32>,
    scratch_size: vec2<f32>,
    scratch_blur: f32,
    downsample: f32,
    blur_mix: f32,
    opacity: f32,
    refraction: f32,
    lens: f32,
    saturation: f32,
    rim_width: f32,
    shadow_blur: f32,
    shadow_offset: f32,
    backing: f32,
    pad: f32,
}

@group(0) @binding(0) var<uniform> glass: GlassParams;
// The copy of the frame, or what the pass before drew.
@group(0) @binding(1) var t_source: texture_2d<f32>;
@group(0) @binding(2) var t_blurred: texture_2d<f32>;
@group(0) @binding(3) var s_linear: sampler;

fn corner_position(vertex_id: u32, rect: vec4<f32>, size: vec2<f32>) -> vec4<f32> {
    let unit = vec2<f32>(f32(vertex_id & 1u), 0.5 * f32(vertex_id & 2u));
    let position = mix(rect.xy, rect.zw, unit);
    return vec4<f32>(position / size * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

// The blur passes draw the copied region, shrunk, from the scratch textures' top left corner on.
@vertex
fn vs_glass_blur(@builtin(vertex_index) vertex_id: u32) -> @builtin(position) vec4<f32> {
    let rect = vec4<f32>(floor(glass.region.xy / glass.downsample),
                         ceil(glass.region.zw / glass.downsample));
    return corner_position(vertex_id, rect, glass.scratch_size);
}

@vertex
fn vs_glass(@builtin(vertex_index) vertex_id: u32) -> @builtin(position) vec4<f32> {
    return corner_position(vertex_id, glass.target_rect, glass.frame_size);
}

// The copy of the frame at a frame position. Outside the region is what an earlier pane left.
fn sample_copy(position: vec2<f32>) -> vec4<f32> {
    let inside = clamp(position, glass.region.xy + 0.5, glass.region.zw - 0.5);
    return textureSampleLevel(t_source, s_linear, inside / glass.frame_size, 0.0);
}

fn scratch_uv(position: vec2<f32>) -> vec2<f32> {
    let inside = clamp(position, floor(glass.region.xy / glass.downsample) + 0.5,
                       ceil(glass.region.zw / glass.downsample) - 0.5);
    return inside / glass.scratch_size;
}

// Each sample is the average of 2 x 2 pixels, so half as many across cover the whole square.
@fragment
fn fs_glass_downsample(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let corner = floor(position.xy) * glass.downsample;
    let steps = i32(glass.downsample * 0.5);
    var sum = vec4<f32>(0.0);
    for (var y = 0; y < steps; y++) {
        for (var x = 0; x < steps; x++) {
            sum += sample_copy(corner + vec2<f32>(f32(x), f32(y)) * 2.0 + 1.0);
        }
    }
    return sum / f32(steps * steps);
}

fn blurred_along(position: vec2<f32>, direction: vec2<f32>) -> vec4<f32> {
    let reach = i32(ceil(glass.scratch_blur * 3.0));
    let falloff = -0.5 / (glass.scratch_blur * glass.scratch_blur);
    var sum = textureSampleLevel(t_source, s_linear, scratch_uv(position), 0.0);
    var total = 1.0;
    for (var i = 1; i <= reach; i++) {
        let distance = f32(i);
        let weight = exp(falloff * distance * distance);
        sum += weight * textureSampleLevel(t_source, s_linear, scratch_uv(position + direction * distance), 0.0);
        sum += weight * textureSampleLevel(t_source, s_linear, scratch_uv(position - direction * distance), 0.0);
        total += 2.0 * weight;
    }
    return sum / total;
}

@fragment
fn fs_glass_blur_x(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return blurred_along(position.xy, vec2<f32>(1.0, 0.0));
}

@fragment
fn fs_glass_blur_y(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return blurred_along(position.xy, vec2<f32>(0.0, 1.0));
}

struct Edge {
    // Negative inside the pane.
    distance: f32,
    // Away from the pane.
    normal: vec2<f32>,
}

fn edge_at(position: vec2<f32>) -> Edge {
    let half_size = glass.shape.zw * 0.5;
    let from_center = position - glass.shape.xy - half_size;
    let side = select(vec2<f32>(-1.0), vec2<f32>(1.0), from_center >= vec2<f32>(0.0));
    let top = select(glass.corner_radii.x, glass.corner_radii.y, side.x > 0.0);
    let bottom = select(glass.corner_radii.w, glass.corner_radii.z, side.x > 0.0);
    let radius = select(top, bottom, side.y > 0.0);

    let from_corner = abs(from_center) - half_size + radius;
    let outside = max(from_corner, vec2<f32>(0.0));
    let length_outside = length(outside);
    var edge: Edge;
    edge.distance = length_outside + min(max(from_corner.x, from_corner.y), 0.0) - radius;
    if (length_outside > 0.001) {
        edge.normal = side * outside / length_outside;
    } else if (from_corner.x > from_corner.y) {
        edge.normal = vec2<f32>(side.x, 0.0);
    } else {
        edge.normal = vec2<f32>(0.0, side.y);
    }
    return edge;
}

// What shows through the pane at a frame position.
fn behind(position: vec2<f32>) -> vec4<f32> {
    let sharp = sample_copy(position);
    if (glass.blur_mix <= 0.0) {
        return sharp;
    }
    let blurred = textureSampleLevel(t_blurred, s_linear, scratch_uv(position / glass.downsample), 0.0);
    return mix(sharp, blurred, glass.blur_mix);
}

fn over(below: vec4<f32>, color: vec3<f32>, alpha: f32) -> vec4<f32> {
    return vec4<f32>(color * alpha, alpha) + below * (1.0 - alpha);
}

fn erf(value: f32) -> f32 {
    let x = value * 1.1283792;
    let xx = x * x;
    let y = x + (0.24295 + (0.03395 + 0.0104 * xx) * xx) * (x * xx);
    return y / sqrt(1.0 + y * y);
}

@fragment
fn fs_glass(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let frame = textureLoad(t_source, vec2<i32>(position.xy), 0);
    let edge = edge_at(position.xy);

    var around = frame;
    if (glass.shadow.a > 0.0) {
        let distance = edge_at(position.xy - vec2<f32>(0.0, glass.shadow_offset)).distance;
        let spread = max(glass.shadow_blur, 0.5) * 1.4142136;
        let cover = 0.5 - 0.5 * erf(clamp(distance / spread, -4.0, 4.0));
        around = over(frame, glass.shadow.rgb, glass.shadow.a * cover * glass.opacity);
    }
    let cover = clamp(0.5 - edge.distance, 0.0, 1.0) * glass.opacity;
    if (cover <= 0.0) {
        return around;
    }

    // A lens as thick as a quarter circle: flat inside, steeper and steeper toward the edge. Red
    // bends a little less than blue.
    let depth = clamp(1.0 + edge.distance / glass.lens, 0.0, 1.0);
    let bend = glass.refraction * (1.0 - sqrt(max(1.0 - depth * depth, 0.0)));
    var color = behind(position.xy - edge.normal * bend);
    if (bend > 0.5) {
        color.r = behind(position.xy - edge.normal * bend * 0.94).r;
        color.b = behind(position.xy - edge.normal * bend * 1.06).b;
    }
    let light = dot(color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = vec4<f32>(clamp(mix(vec3<f32>(light), color.rgb, glass.saturation), vec3<f32>(0.0), vec3<f32>(color.a)),
                      color.a);
    color = over(color, glass.tint.rgb, glass.tint.a);
    // Where the window has nothing behind the pane, the desktop would show unblurred.
    color += vec4<f32>(glass.tint.rgb, 1.0) * glass.backing * (1.0 - color.a);

    if (glass.rim_width > 0.0) {
        // Lit from the top left, with the light that went through leaving at the bottom right.
        let facing = dot(edge.normal, vec2<f32>(-0.5547, -0.83205));
        let line = clamp(1.0 - abs(edge.distance + 0.5 * glass.rim_width) / glass.rim_width, 0.0, 1.0);
        let lit = 0.3 + 0.7 * pow(abs(facing), 1.5) * select(0.6, 1.0, facing > 0.0);
        let glow = 0.12 * depth * depth * depth;
        color = over(color, glass.rim.rgb, glass.rim.a * clamp(line * lit + glow, 0.0, 1.0));
    }
    return mix(around, color, cover);
}

// The pane where the frame can't be copied: its tint, thick enough to read text on, and its rim.
@fragment
fn fs_glass_plain(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let edge = edge_at(position.xy);
    let cover = clamp(0.5 - edge.distance, 0.0, 1.0) * glass.opacity;
    var color = over(vec4<f32>(0.0), glass.tint.rgb, max(glass.tint.a, 0.92));
    let line = clamp(1.0 - abs(edge.distance + 0.5 * glass.rim_width) / max(glass.rim_width, 0.01), 0.0, 1.0);
    color = over(color, glass.rim.rgb, glass.rim.a * line * 0.5);
    return color * cover;
}

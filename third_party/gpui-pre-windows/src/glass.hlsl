// Arke: panes of glass (`gpui::Glass`). Their passes read their numbers from one constant buffer
// (`gpui::GlassParams`) and the frame's colors from a copy. `shaders_glass.wgsl` in gpui-pre-wgpu
// is its counterpart; keep the two in step.
//
// The frame's colors are premultiplied, and so are the copies.

cbuffer GlassParams: register(b2) {
    float4 glass_shape;
    float4 glass_corner_radii;
    float4 glass_target;
    float4 glass_region;
    float4 glass_tint;
    float4 glass_rim;
    float4 glass_shadow;
    float2 glass_frame_size;
    float2 glass_scratch_size;
    float glass_scratch_blur;
    float glass_downsample;
    float glass_blur_mix;
    float glass_opacity;
    float glass_refraction;
    float glass_lens;
    float glass_saturation;
    float glass_rim_width;
    float glass_shadow_blur;
    float glass_shadow_offset;
    float glass_backing;
    float glass_pad;
};

// `t_sprite` is the copy of the frame, or what the pass before drew. The paths' buffers stay bound
// to t2 and t3 for the whole frame.
Texture2D<float4> t_glass_blurred: register(t4);

float4 glass_corner_position(uint vertex_id, float4 rect, float2 size) {
    float2 unit_vertex = float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
    float2 position = lerp(rect.xy, rect.zw, unit_vertex);
    return float4(position / size * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

// The blur passes draw the copied region, shrunk, from the scratch textures' top left corner on.
float4 glass_scratch_position(uint vertex_id) {
    float4 rect = float4(floor(glass_region.xy / glass_downsample),
                         ceil(glass_region.zw / glass_downsample));
    return glass_corner_position(vertex_id, rect, glass_scratch_size);
}

float4 glass_downsample_vertex(uint vertex_id: SV_VertexID): SV_Position {
    return glass_scratch_position(vertex_id);
}

float4 glass_blur_x_vertex(uint vertex_id: SV_VertexID): SV_Position {
    return glass_scratch_position(vertex_id);
}

float4 glass_blur_y_vertex(uint vertex_id: SV_VertexID): SV_Position {
    return glass_scratch_position(vertex_id);
}

float4 glass_vertex(uint vertex_id: SV_VertexID): SV_Position {
    return glass_corner_position(vertex_id, glass_target, glass_frame_size);
}

// The copy of the frame at a frame position. Outside the region is what an earlier pane left.
float4 glass_sample_copy(float2 position) {
    float2 inside = clamp(position, glass_region.xy + 0.5, glass_region.zw - 0.5);
    return t_sprite.SampleLevel(s_sprite, inside / glass_frame_size, 0.0);
}

float2 glass_scratch_uv(float2 position) {
    float2 inside = clamp(position, floor(glass_region.xy / glass_downsample) + 0.5,
                          ceil(glass_region.zw / glass_downsample) - 0.5);
    return inside / glass_scratch_size;
}

// Each sample is the average of 2 x 2 pixels, so half as many across cover the whole square.
float4 glass_downsample_fragment(float4 position: SV_Position): SV_Target {
    float2 corner = floor(position.xy) * glass_downsample;
    int steps = int(glass_downsample * 0.5);
    float4 sum = float4(0.0, 0.0, 0.0, 0.0);
    [loop] for (int y = 0; y < steps; y++) {
        [loop] for (int x = 0; x < steps; x++) {
            sum += glass_sample_copy(corner + float2(float(x), float(y)) * 2.0 + 1.0);
        }
    }
    return sum / float(steps * steps);
}

float4 glass_blurred_along(float2 position, float2 direction) {
    int reach = int(ceil(glass_scratch_blur * 3.0));
    float falloff = -0.5 / (glass_scratch_blur * glass_scratch_blur);
    float4 sum = t_sprite.SampleLevel(s_sprite, glass_scratch_uv(position), 0.0);
    float total = 1.0;
    [loop] for (int i = 1; i <= reach; i++) {
        float offset = float(i);
        float weight = exp(falloff * offset * offset);
        sum += weight * t_sprite.SampleLevel(s_sprite, glass_scratch_uv(position + direction * offset), 0.0);
        sum += weight * t_sprite.SampleLevel(s_sprite, glass_scratch_uv(position - direction * offset), 0.0);
        total += 2.0 * weight;
    }
    return sum / total;
}

float4 glass_blur_x_fragment(float4 position: SV_Position): SV_Target {
    return glass_blurred_along(position.xy, float2(1.0, 0.0));
}

float4 glass_blur_y_fragment(float4 position: SV_Position): SV_Target {
    return glass_blurred_along(position.xy, float2(0.0, 1.0));
}

struct GlassEdge {
    // Negative inside the pane.
    float dist;
    // Away from the pane.
    float2 normal;
};

GlassEdge glass_edge_at(float2 position) {
    float2 half_size = glass_shape.zw * 0.5;
    float2 from_center = position - glass_shape.xy - half_size;
    float2 side = float2(from_center.x >= 0.0 ? 1.0 : -1.0, from_center.y >= 0.0 ? 1.0 : -1.0);
    float top = side.x > 0.0 ? glass_corner_radii.y : glass_corner_radii.x;
    float bottom = side.x > 0.0 ? glass_corner_radii.z : glass_corner_radii.w;
    float radius = side.y > 0.0 ? bottom : top;

    float2 from_corner = abs(from_center) - half_size + radius;
    float2 outside = max(from_corner, float2(0.0, 0.0));
    float length_outside = length(outside);
    GlassEdge edge;
    edge.dist = length_outside + min(max(from_corner.x, from_corner.y), 0.0) - radius;
    if (length_outside > 0.001) {
        edge.normal = side * outside / length_outside;
    } else if (from_corner.x > from_corner.y) {
        edge.normal = float2(side.x, 0.0);
    } else {
        edge.normal = float2(0.0, side.y);
    }
    return edge;
}

// What shows through the pane at a frame position.
float4 glass_behind(float2 position) {
    float4 sharp = glass_sample_copy(position);
    float4 blurred = t_glass_blurred.SampleLevel(s_sprite, glass_scratch_uv(position / glass_downsample), 0.0);
    return lerp(sharp, blurred, glass_blur_mix);
}

float4 glass_over(float4 below, float3 color, float alpha) {
    return float4(color * alpha, alpha) + below * (1.0 - alpha);
}

float glass_erf(float value) {
    float x = value * 1.1283792;
    float xx = x * x;
    float y = x + (0.24295 + (0.03395 + 0.0104 * xx) * xx) * (x * xx);
    return y / sqrt(1.0 + y * y);
}

float4 glass_fragment(float4 position: SV_Position): SV_Target {
    float4 frame = t_sprite.Load(int3(int2(position.xy), 0));
    GlassEdge edge = glass_edge_at(position.xy);

    float4 around = frame;
    if (glass_shadow.a > 0.0) {
        float shadow_distance = glass_edge_at(position.xy - float2(0.0, glass_shadow_offset)).dist;
        float spread = max(glass_shadow_blur, 0.5) * 1.4142136;
        float shadow_cover = 0.5 - 0.5 * glass_erf(clamp(shadow_distance / spread, -4.0, 4.0));
        around = glass_over(frame, glass_shadow.rgb, glass_shadow.a * shadow_cover * glass_opacity);
    }
    float cover = saturate(0.5 - edge.dist) * glass_opacity;
    if (cover <= 0.0) {
        return around;
    }

    // A lens as thick as a quarter circle: flat inside, steeper and steeper toward the edge. Red
    // bends a little less than blue.
    float depth = saturate(1.0 + edge.dist / glass_lens);
    float bend = glass_refraction * (1.0 - sqrt(max(1.0 - depth * depth, 0.0)));
    float4 color = glass_behind(position.xy - edge.normal * bend);
    if (bend > 0.5) {
        color.r = glass_behind(position.xy - edge.normal * bend * 0.94).r;
        color.b = glass_behind(position.xy - edge.normal * bend * 1.06).b;
    }
    float light = dot(color.rgb, GRAYSCALE_FACTORS);
    color.rgb = clamp(lerp(float3(light, light, light), color.rgb, glass_saturation),
                      float3(0.0, 0.0, 0.0), color.aaa);
    color = glass_over(color, glass_tint.rgb, glass_tint.a);
    // Where the window has nothing behind the pane, the desktop would show unblurred.
    color += float4(glass_tint.rgb, 1.0) * glass_backing * (1.0 - color.a);

    if (glass_rim_width > 0.0) {
        // Lit from the top left, with the light that went through leaving at the bottom right.
        float facing = dot(edge.normal, float2(-0.5547, -0.83205));
        float rim_line = saturate(1.0 - abs(edge.dist + 0.5 * glass_rim_width) / glass_rim_width);
        float lit = 0.3 + 0.7 * pow(abs(facing), 1.5) * (facing > 0.0 ? 1.0 : 0.6);
        float glow = 0.12 * depth * depth * depth;
        color = glass_over(color, glass_rim.rgb, glass_rim.a * saturate(rim_line * lit + glow));
    }
    return lerp(around, color, cover);
}

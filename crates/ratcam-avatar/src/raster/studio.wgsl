struct View {
    vp: mat4x4f,
    eye: vec4f,
    direction: vec4f,
    size: vec4f,
    top: vec4f,
    bottom: vec4f,
    wire: vec4f,
    contact: vec4f,
    groom: array<vec4f, 16>,
}
@group(0) @binding(0) var<uniform> view: View;

struct Surface {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) @interpolate(perspective, centroid) color: vec4f,
    @location(3) @interpolate(flat) kind: f32,
    @location(4) @interpolate(linear) bary: vec3f,
    @location(5) coverage: f32,
}

@vertex fn vertex(@location(0) p: vec4f, @location(1) n: vec4f, @location(2) color: vec4f,
                  @builtin(vertex_index) i: u32) -> Surface {
    var bary = vec3f(0);
    bary[i % 3u] = 1.0;
    return Surface(select(view.vp * vec4f(p.xyz,1), p, n.w > 0.0), p.xyz, n.xyz, color, n.w, bary, p.w);
}

fn backdrop(p: vec2f) -> vec3f {
    let uv = p / view.size.xy;
    let offset = p - 0.5 * view.size.xy;
    var bg = mix(view.top.rgb, view.bottom.rgb, uv.y);
    if view.size.z > 0.0 {
        let step = max(6.0, 0.05 * view.size.y * length(vec3f(view.vp[0].y,view.vp[1].y,view.vp[2].y)));
        let grid = abs(fract(offset / step + 0.5) - 0.5) * step;
        return bg + 0.09 * (1.0 - smoothstep(0.0, view.direction.w, min(grid.x, grid.y)));
    }
    if view.wire.w > 0.0 { return bg; }
    let halo = uv - vec2f(0.45, 0.5);
    bg = bg * 0.56 + vec3f(0.10, 0.11, 0.13) * exp(-6.0 * dot(halo, halo));
    if view.contact.z > 0.0 {
        let delta = p - view.contact.xy - vec2f(0, 0.035 * view.contact.z);
        let floor = smoothstep(-0.4, 0.1, delta.y / view.contact.z);
        let q = delta / (view.contact.z * vec2f(1, view.contact.w));
        let shadow = 0.63 * exp(-6.0 * dot(q,q)) + 0.3 * exp(-1.1 * dot(q,q));
        bg = (bg + 0.13 * floor) * (1.0 - shadow);
    }
    return bg;
}

// Cook-Torrance dielectric, GGX distribution and Schlick-GGX visibility.
fn light(n: vec3f, v: vec3f, l: vec3f, base: vec3f, rough: f32) -> vec3f {
    let h = normalize(l + v);
    let nv = max(0.001, dot(n, v));
    let nl = max(0.0, dot(n, l));
    let nh = max(0.0, dot(n, h));
    let a2 = rough * rough * rough * rough;
    let b = nh * nh * (a2 - 1.0) + 1.0;
    let d = a2 / (3.14159 * b * b);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let vis = 0.25 / (mix(nv, 1.0, k) * mix(nl, 1.0, k));
    let f = 0.04 + 0.96 * pow(1.0 - saturate(dot(v,h)), 5.0);
    return nl * (base * (1.0 - f) / 3.14159 + f * d * vis);
}

@fragment fn pixel(s: Surface) -> @location(0) vec4f {
    let edges = s.bary / max(fwidth(s.bary), vec3f(0.00001));
    // World-space direction of increasing texture V in the triangle plane.
    let dx = dpdx(s.world);
    let dy = dpdy(s.world);
    let strand = cross(cross(dx, dy), dy * dpdx(s.color.w) - dx * dpdy(s.color.w));
    if s.kind == 1.0 { return vec4f(backdrop(s.clip.xy), 1); }
    if s.kind == 2.0 { return vec4f(s.color.rgb, 1); }
    let v = select(normalize(view.eye.xyz - s.world), view.direction.xyz, view.eye.w > 0.0);
    let n = normalize(select(-s.normal, s.normal, dot(v,s.normal) >= 0.0));
    if s.kind == -2.0 {
        let t = clamp(s.color.w * 16.0 - 0.5, 0.0, 15.0);
        let band = mix(view.groom[u32(t)], view.groom[min(u32(t)+1u, 15u)], fract(t));
        // Compress the ramp at subpixel widths so its dark tip doesn't
        // become an isolated black sample against the underlying coat.
        let albedo = s.color.rgb * (0.31 + 0.93 * band.rgb);
        let l = normalize(vec3f(-0.55,0.85,0.65));
        let h = normalize(l + v);
        let tangent = strand * inverseSqrt(max(dot(strand,strand), 1e-30));
        let sin_th = sqrt(saturate(1.0 - pow(abs(dot(tangent,h)), 2.0)));
        let wrap = saturate((dot(n,l)+0.35) / 1.35);
        let glint = 0.085 * pow(sin_th, 22.0) * wrap;
        let rim = saturate(dot(n,normalize(vec3f(0.6,0.7,-0.8))));
        let lit = albedo * (vec3f(0.42,0.46,0.51) + wrap*vec3f(1.13,1.02,0.9) + 0.75*rim)
                + glint * vec3f(1.0,0.91,0.78);
        let rgb = pow(lit / (1.0 + 0.5 * lit), vec3f(1.0/2.2));
        let wire = 1.0 - smoothstep(0.25, 1.15 * view.direction.w, min(edges.x, min(edges.y, edges.z)));
        return vec4f(mix(rgb, view.wire.rgb, wire * min(1.0, 1.8 * view.wire.w)), saturate(band.a));
    }
    let base = select(pow(s.color.rgb, vec3f(1.9)), s.color.rgb, s.kind < 0.0);
    let key = light(n, v, normalize(vec3f(-0.55,0.85,0.65)), base, s.color.w);
    let fill = light(n, v, normalize(vec3f(0.8,0.2,0.45)), base, s.color.w);
    let rim = light(n, v, normalize(vec3f(0.6,0.7,-0.8)), base, s.color.w);
    let lit = base * (0.16 + 0.08 * n.y) + key * vec3f(4.4,3.95,3.55)
            + fill * vec3f(1.15,1.45,1.85) + rim * vec3f(3.7,4.1,4.6);
    let mapped = pow(lit / (1.0 + 0.5 * lit), vec3f(1.0/2.2));
    let color = select(vec3f(0.55,0.57,0.6), mapped, view.size.w > 0.0);
    let edge = 1.0 - smoothstep(0.25, 1.15 * view.direction.w, min(edges.x, min(edges.y, edges.z)));
    return vec4f(mix(color, view.wire.rgb, edge * min(1.0, 1.8 * view.wire.w)), s.coverage);
}

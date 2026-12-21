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
    pads: array<vec4f, 2>,
}
@group(0) @binding(0) var<uniform> view: View;

struct Strand {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(linear) data: vec4f,
}

@vertex fn strand_vertex(@location(0) clip: vec4f, @location(1) data: vec4f) -> Strand {
    return Strand(clip, data);
}

@fragment fn strand_pixel(s: Strand) -> @location(0) vec4f {
    let d = abs(s.data.x);
    let t = s.data.y;
    let radius = (0.35 - 0.19*t) * s.data.z;
    let core = saturate(radius + 0.5 - d) - saturate(0.5 - radius - d);
    let outer = saturate(radius + 0.70 - d) - saturate(0.30 - radius - d);
    let edge = 0.34 * (outer - core);
    let alpha = core + edge;
    let glint = exp(-36.0*(t-0.36)*(t-0.36));
    let pale = mix(vec3f(0.94,0.88,0.79), vec3f(0.66,0.59,0.53), smoothstep(0.30,0.74,t));
    let hair = mix(pale, vec3f(0.31,0.23,0.18), s.data.w) + 0.08*glint;
    let color = (hair * core + vec3f(0.12,0.08,0.06) * edge) / max(alpha, 1e-5);
    let fade = (0.46 + 0.54*smoothstep(0.0,0.23,t)) * (1.0 - smoothstep(0.75,1.0,t));
    return vec4f(color, alpha * fade * mix(0.98,0.76,s.data.w));
}

struct Surface {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) @interpolate(perspective, centroid) color: vec4f,
    @location(3) @interpolate(flat) kind: f32,
    @location(4) @interpolate(linear) bary: vec3f,
    @location(5) coverage: f32,
    @location(6) @interpolate(perspective, centroid) mask: f32,
    @location(7) @interpolate(perspective, centroid) transfer: vec2f,
}

@vertex fn vertex(@location(0) p: vec4f, @location(1) n: vec4f, @location(2) color: vec4f,
                  @builtin(vertex_index) i: u32) -> Surface {
    var bary = vec3f(0);
    bary[i % 3u] = 1.0;
    // Clip baked glint triangles out of this path; CPU still draws them.
    let clip = select(view.vp * vec4f(p.xyz,1), p, n.w > 0.0);
    let hidden = n.w == -5.0 || (n.w == -6.0 && view.top.w > 0.0);
    let kind = ceil(n.w);
    // Packed coverage, key visibility and diffuse return are exact in 24 bits.
    let bits = u32(max(0.0,-p.w-1.0));
    let transfer = vec2f(vec2u(bits >> 8u,bits) & vec2u(255u))/255.0;
    let coverage = select(p.w, f32(bits >> 16u)/255.0, p.w < 0.0);
    return Surface(select(clip, vec4f(2,2,2,1), hidden), p.xyz, n.xyz, color, kind, bary,
        coverage, 2.0*(kind-n.w), select(vec2f(-1),transfer,p.w < 0.0));
}

// Out-of-focus room behind the subject. Analytic contours, not a captured
// camera image; the transition width is the circle of confusion at each depth.
fn soft_box(p: vec2f, center: vec2f, half_size: vec2f, blur: f32) -> f32 {
    let q = abs(p-center) - half_size;
    let d = length(max(q,vec2f(0))) + min(max(q.x,q.y),0.0);
    return 1.0-smoothstep(-blur,blur,d);
}

fn room(uv: vec2f) -> vec3f {
    let x = uv.x;
    let y = uv.y;
    // Plaster in indirect daylight, window reveal and gauze curtain.
    let light = smoothstep(0.08,0.73,x) * (1.0-0.45*y);
    var c = mix(vec3f(0.60,0.57,0.54),vec3f(0.82,0.79,0.74),light);
    c += 0.08 * (0.75-y);
    let recess = vec2f(x, y-0.05*x);
    c -= 0.12 * soft_box(recess,vec2f(0.08,0.27),vec2f(0.28,0.017),0.045);
    c -= 0.19 * soft_box(recess,vec2f(0.015,0.19),vec2f(0.08,0.075),0.049);
    c *= 1.0 - 0.24 * soft_box(uv,vec2f(0.89,0.38),vec2f(0.02,0.8),0.052);
    // Expose plaster separately from the window before compositing fur.
    let photo = view.top.w > 1.5;
    if photo {
        let plaster = vec3f(0.61,0.62,0.61);
        let bounce = select(0.0,1.0-smoothstep(0.20,0.68,x),view.top.w > 2.5);
        c *= mix(plaster,vec3f(1.0,0.985,0.95),bounce);
    }
    c = mix(c,vec3f(1.0,1.0,1.0),smoothstep(0.91,0.95,x));
    c -= vec3f(0.13,0.11,0.08)*soft_box(uv,vec2f(0.976,0.45),vec2f(0.008,0.6),0.024);
    let sill = vec2f(x,y-0.55*x);
    let window_side = smoothstep(0.87,0.92,x);
    c = mix(c,vec3f(0.55,0.51,0.45),window_side*smoothstep(0.07,0.13,sill.y));
    c += 0.24 * window_side * soft_box(sill,vec2f(1.0,0.085),vec2f(0.16,0.014),0.024);
    // Shadow behind the sofa, cushions and a sunlit linen pillow.
    let seat = vec2f(x,y-0.045*x);
    c *= 1.0 - 0.29*smoothstep(0.47,0.66,seat.y);
    c = mix(c,vec3f(0.34,0.32,0.31),soft_box(seat,vec2f(0.16,0.88),vec2f(0.28,0.29),0.047));
    c = mix(c,vec3f(0.52,0.49,0.46),soft_box(seat,vec2f(0.23,0.85),vec2f(0.12,0.20),0.033));
    let pillow = vec2f(x-0.084*y, y+0.23*x);
    c = mix(c,vec3f(0.80,0.77,0.70)-0.28*(y-0.75),soft_box(pillow,vec2f(-0.03,0.92),vec2f(0.079,0.22),0.046));
    // Sunlit table and a potted plant in the middle distance.
    c = mix(c,vec3f(0.46,0.32,0.20),soft_box(uv,vec2f(0.84,0.75),vec2f(0.113,0.027),0.029));
    c = mix(c,vec3f(0.30,0.23,0.17),soft_box(uv,vec2f(0.92,0.93),vec2f(0.011,0.16),0.017));
    let pot = soft_box(uv,vec2f(0.855,0.658),vec2f(0.037,0.056),0.023);
    c = mix(c,vec3f(0.82,0.81,0.78)+3.9*(x-0.85),pot);
    c -= soft_box(uv,vec2f(0.853,0.57),vec2f(0.006,0.055),0.023)*0.18;
    for (var i=0; i<23; i++) {
        let f = f32(i);
        let branch = vec2f(sin(2.4*f)*0.041,cos(1.7*f)*0.077);
        let d = (uv - vec2f(0.849,0.525) - branch) * vec2f(1.77,1.0);
        let leaf = 1.0 - smoothstep(0.0,0.052,length(d));
        c = mix(c,vec3f(0.22,0.27,0.15) + 0.18*sin(f*0.9),0.73*leaf);
    }
    if photo { c *= 1.0 - 0.13*smoothstep(0.53,0.77,y); }
    let shade = 1.0 - 0.23*dot(uv-0.5,uv-0.5) - 0.12*smoothstep(0.75,1.1,y);
    return c * shade;
}


fn backdrop(p: vec2f) -> vec3f {
    let uv = p / view.size.xy;
    if view.top.w > 0.0 { return room(uv); }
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

// Millimetres in the model plane. The occluder follows the posed heel,
// not the projected hand centre. Raised hands cast a broader, fainter shadow.
fn sill(p: vec2f) -> vec3f {
    let window = smoothstep(-70.0,75.0,p.x);
    var wood = mix(vec3f(0.56,0.48,0.40),vec3f(0.76,0.67,0.56),window);
    wood *= 0.87+0.13*smoothstep(50.0,66.0,p.y);
    for (var i=0; i<2; i++) {
        let pad = view.pads[i].xyz;
        let h = max(0.0,pad.y-96.8);
        // Project a low pad occluder away from the window, with a tighter
        // heel contact at zero clearance. The penumbra widens on release.
        let delta = p-pad.xz;
        let shadow = (delta+vec2f(0.94,-0.36)*(5.5+1.35*h))/(vec2f(12.0,8.0)+0.8*h);
        let heel = delta/vec2f(8.5,5.8);
        wood *= 1.0-0.56*exp(-dot(shadow,shadow)-0.21*h)
                   -0.46*exp(-dot(heel,heel)-0.58*h);
    }
    return wood;
}

@fragment fn pixel(s: Surface) -> @location(0) vec4f {
    let edges = s.bary / max(fwidth(s.bary), vec3f(0.00001));
    // World-space direction of increasing texture V in the triangle plane.
    let dx = dpdx(s.world);
    let dy = dpdy(s.world);
    let strand = cross(cross(dx, dy), dy * dpdx(s.color.w) - dx * dpdy(s.color.w));
    if s.kind == 1.0 { return vec4f(backdrop(s.clip.xy), 1); }
    if s.kind == 2.0 { return vec4f(s.color.rgb, 1); }
    if s.kind == -19.0 { return vec4f(sill(s.color.xy), 1); }
    let v = select(normalize(view.eye.xyz - s.world), view.direction.xyz, view.eye.w > 0.0);
    let n = normalize(select(-s.normal, s.normal, dot(v,s.normal) >= 0.0));
    let daylight = view.top.w > 0.0;
    let relit = view.top.w > 2.5 && s.transfer.x >= 0.0;
    let window = select(normalize(vec3f(0.94,0.39,0.26)),normalize(vec3f(0.94,0.45,-0.36)),relit);
    let warm = normalize(vec3f(-0.80,0.25,0.45));
    var room = vec3f(1.0,0.90,0.80)*(0.055+s.transfer.y*(0.85+0.24*saturate(dot(n,warm))));
    if view.top.w > 3.5 && relit && (s.kind == -7.0 || s.kind == -8.0) {
        // Room lighting replaces baked cover, freeing its channel for a
        // bind-space coat weight. Only the diffuse return changes.
        let shade = 1.0-smoothstep(0.0,0.65,dot(n,window));
        room *= mix(vec3f(1.0),vec3f(0.53,0.65,0.79)*(1.0-0.30*shade),s.mask);
    }
    let broad = saturate((dot(n,window)+0.45)/1.45);
    let direct = vec3f(1.0,0.98,0.95)*s.transfer.x*broad;
    if s.kind == -2.0 || s.kind == -7.0 {
        let t = clamp(s.color.w * 16.0 - 0.5, 0.0, 15.0);
        let band = mix(view.groom[u32(t)], view.groom[min(u32(t)+1u, 15u)], fract(t));
        // Compress the ramp at subpixel widths so its dark tip doesn't
        // become an isolated black sample against the underlying coat.
        let albedo = s.color.rgb * (0.31 + 0.93 * band.rgb);
        let l = select(normalize(vec3f(-0.55,0.85,0.65)), window, daylight);
        let h = normalize(l + v);
        let tangent = strand * inverseSqrt(max(dot(strand,strand), 1e-30));
        let sin_th = sqrt(saturate(1.0 - pow(abs(dot(tangent,h)), 2.0)));
        let wrap = saturate((dot(n,l)+0.35) / 1.35);
        let glint = 0.085 * pow(sin_th, 22.0) * wrap;
        let rim = saturate(dot(n,normalize(vec3f(0.6,0.7,-0.8))));
        var lit = albedo * (vec3f(0.42,0.46,0.51) + wrap*vec3f(1.13,1.02,0.9) + 0.75*rim)
                + glint * vec3f(1.0,0.91,0.78);
        if daylight {
            let edge = pow(saturate(1.0 - dot(n,v)), 2.0);
            let sun = pow(wrap,1.6);
            let bounce = vec3f(0.31,0.31,0.32) + 0.075 * n.y;
            lit = albedo * (bounce + sun * vec3f(2.65,2.55,2.46))
                + (1.9 * glint * sun + 0.26 * edge * rim) * vec3f(1.0,0.95,0.84);
        }
        if s.kind == -7.0 {
            // -grad(V) points from the root pair toward the tip. Offset two
            // longitudinal highlights in opposite directions along the shaft.
            let slope = dot(tangent,h);
            let surface = exp2(-54.0 * (slope-0.085) * (slope-0.085));
            let scatter = exp2(-13.0 * (slope+0.19) * (slope+0.19));
            let shaft = saturate(1.0-s.color.w);
            let depth = smoothstep(0.06,0.62,shaft);
            let cover = 1.0-0.66*saturate(s.mask);
            let tip = smoothstep(0.67,0.99,shaft);
            let fibre = albedo * mix(0.81,1.09,depth) * (1.0-0.22*tip);
            let exposure = select(wrap, pow(wrap,1.6), daylight);
            let key_scale = select(1.21,2.95,daylight);
            let diffuse = fibre * (vec3f(0.32,0.34,0.38) + vec3f(1.0,0.96,0.91)*exposure*key_scale + 0.52*rim);
            let sheen = 0.103*surface*vec3f(1.0,0.97,0.91) + 0.32*scatter*sqrt(max(fibre,vec3f(0.0)));
            // Exposed clumps collect soft skylight. The baked cover fades
            // toward the tip, so compensate before identifying open roots.
            let root_cover = s.mask / max(0.30,1.0-0.70*shaft);
            let open = 1.0-smoothstep(0.02,0.63,root_cover);
            let sky_fill = vec3f(0.97,1.04,1.075) * (1.0 + open*(0.21+0.37*exposure));
            lit = cover * (diffuse * sky_fill + sheen * (0.32+0.68*depth-0.43*tip) * (exposure+0.35*rim));
            if relit {
                // The bake already contains occlusion. Do not multiply by cover again.
                lit = fibre*(room+2.85*direct) + sheen*(0.32+0.68*depth-0.43*tip)*direct;
            }
        }
        let rgb = pow(lit / (1.0 + 0.5 * lit), vec3f(1.0/2.2));
        let wire = 1.0 - smoothstep(0.25, 1.15 * view.direction.w, min(edges.x, min(edges.y, edges.z)));
        return vec4f(mix(rgb, view.wire.rgb, wire * min(1.0, 1.8 * view.wire.w)), saturate(band.a));
    }
    let base = select(pow(s.color.rgb, vec3f(1.9)), s.color.rgb, s.kind < 0.0);
    let key = light(n, v, normalize(vec3f(-0.55,0.85,0.65)), base, s.color.w);
    let fill = light(n, v, normalize(vec3f(0.8,0.2,0.45)), base, s.color.w);
    let rim = light(n, v, normalize(vec3f(0.6,0.7,-0.8)), base, s.color.w);
    var lit = base * (0.16 + 0.08 * n.y) + key * vec3f(4.4,3.95,3.55)
            + fill * vec3f(1.15,1.45,1.85) + rim * vec3f(3.7,4.1,4.6);
    if daylight {
        let key_light = light(n, v, window, base, max(0.24,s.color.w));
        let soft = saturate((dot(n,window) + 0.45) / 1.45);
        lit = base * (0.22 + 0.06 * n.y + 0.45 * soft)
            + key_light * vec3f(6.1,5.7,5.2) + rim * vec3f(1.8,1.7,1.5);
        if s.kind == -3.0 {
            // Thin ear rims pass warm light even on the unlit side.
            let thin = pow(1.0 - saturate(dot(n,v)), 1.6);
            let through = saturate(-dot(n,window));
            lit += vec3f(0.81,0.22,0.15) * (0.07 + 0.45*through + 0.90*thin);
        }
    }
    if s.kind == -8.0 {
        // Undercoat shares clump occlusion, but not the guard hair glint.
        let open = 1.0-smoothstep(0.02,0.67,s.mask);
        lit *= (1.0-0.46*saturate(s.mask)) * (1.0+0.24*open) * vec3f(0.97,1.04,1.075);
    }
    if s.kind <= -9.0 && s.kind >= -12.0 {
        // Pinna, Foot, Nose and Lip: wrap diffuse past the terminator, keep
        // the surface reflection and transmit warm light through thin areas.
        let l = select(normalize(vec3f(-0.55,0.85,0.65)),window,daylight);
        let nl = dot(n,l);
        let edge = 1.0-saturate(dot(n,v));
        let wrap = saturate((nl+0.55)/1.55) - saturate(nl);
        let back = saturate(-nl) + 0.45*saturate(dot(n,normalize(vec3f(0.6,0.7,-0.8))));
        let thin = saturate(s.mask);
        let strength = select(0.28,0.87,s.kind == -9.0);
        let transmitted = strength*(thin*(0.14+0.86*back+edge*edge) + 0.13*sqrt(thin));
        if s.kind == -11.0 {
            // Broaden the nose highlight without making the whole pad oily.
            let soft = light(n,v,l,base,max(0.52,s.color.w));
            lit = mix(lit, 0.6*base+soft*vec3f(5.8,5.5,5.1), 0.58);
        }
        lit = lit*0.81 + base*vec3f(1.05,0.66,0.49)*wrap
            + vec3f(0.94,0.42,0.31)*transmitted;
    }
    if s.kind <= -13.0 {
        // Moving lip contact and depth are baked into base, not a screen
        // decal. Do not light the backing's centre fold like exposed skin.
        let l = select(normalize(vec3f(-0.55,0.85,0.65)),window,daylight);
        let matte = saturate(s.color.w);
        let facing = saturate(dot(n,l));
        if s.kind == -13.0 {
            lit = base * (0.86+0.22*facing);
        } else if s.kind == -14.0 {
            let soft = light(n,v,l,base,0.68);
            lit = base*(0.64+0.26*facing) + soft*(1.2-0.64*matte);
        } else if s.kind == -15.0 {
            // The narrow median cleft is a tube. Ignore its radial normals:
            // the surrounding pad faces the viewer, not the sides of the tube.
            let pad = vec3f(0.116,0.097,0.085) * (0.74+0.50*saturate(dot(l,v)));
            lit = mix(base*0.62, pad, matte);
        } else {
            // Foot, nose, lip. Broaden the reflected window and let the
            // authored matte mask attenuate specular, not diffuse pigment.
            let wrap = saturate((dot(n,l)+0.52)/1.52);
            let rough = mix(0.36,0.68,matte);
            let surface = light(n,v,l,base,rough);
            let diffuse = base*(vec3f(0.33,0.34,0.38)+wrap*vec3f(1.37,1.25,1.17));
            let back = saturate(-dot(n,l)) + 0.45*pow(1.0-saturate(dot(n,v)),2.0);
            let through = vec3f(0.24,0.095,0.074)*saturate(s.mask)*back;
            let softness = select(0.54*matte,matte,s.kind == -18.0);
            let reflected = light(n,v,normalize(vec3f(0.6,0.7,-0.8)),base,rough);
            lit = mix(0.41*base + 5.2*surface,diffuse,softness) + through
                + reflected * (1.0-matte) * 1.3;
        }
    }
    if relit {
        let matte = select(0.72,s.color.w,s.kind <= -16.0);
        let spec = light(n,v,window,base,mix(0.38,0.70,matte));
        let bounce = select(room,room*0.82,s.kind == -16.0);
        lit = base*(bounce+1.52*direct) + spec*(1.4-0.65*matte)*s.transfer.x;
        if s.kind == -9.0 {
            let edge = 1.0-saturate(dot(n,v));
            lit += vec3f(0.94,0.39,0.24)*s.mask*s.transfer.x*
                (0.16+0.78*saturate(-dot(n,window))+0.45*edge*edge);
        } else if s.kind <= -10.0 {
            lit += vec3f(0.24,0.095,0.074)*s.mask*s.transfer.x*saturate(-dot(n,window));
        }
    }
    if s.kind == -4.0 {
        // The wet surface reflects the window rather than a point lamp.
        let ray = reflect(-v,n);
        let pane = ray.xy - vec2f(0.42,0.43);
        let sky = smoothstep(-0.07,0.74,ray.y);
        let iris = base * (0.67 + 1.35*saturate(-n.y));
        let fresnel = 0.04 + 0.96 * pow(1.0-saturate(dot(n,v)),5.0);
        let bounce = vec3f(0.60,0.72,0.88) * (0.009*sky + fresnel*(0.032+0.10*sky));
        if view.bottom.w > 0.0 {
            // Round the pane before feathering it. With no dark bars to average
            // into the highlight, use a lower gain to keep the same call-size peak.
            let radius = 0.16;
            let q = abs(pane) - (vec2f(0.19,0.22) - vec2f(radius));
            let distance = length(max(q,vec2f(0))) + min(max(q.x,q.y),0.0) - radius;
            let glass = (1.0 - smoothstep(-0.13,0.13,distance))
                        * smoothstep(-0.18,0.23,ray.z);
            lit = iris + bounce + vec3f(1.0,0.98,0.91) * glass * 1.32;
        } else {
            let glass = soft_box(pane,vec2f(0),vec2f(0.245,0.285),0.115)
                        * smoothstep(-0.18,0.23,ray.z);
            let bars = 0.12 + 0.88*smoothstep(0.0,0.08,min(abs(pane.x),abs(pane.y+0.08)));
            let softbox = exp(-46.0 * dot(ray.xy+vec2f(0.52,-0.19),ray.xy+vec2f(0.52,-0.19))) * saturate(ray.z);
            lit = iris + bounce + 0.17*softbox + vec3f(1.0,0.98,0.91) * glass * bars * 1.60;
        }
    }
    let mapped = pow(lit / (1.0 + 0.5 * lit), vec3f(1.0/2.2));
    let color = select(vec3f(0.55,0.57,0.6), mapped, view.size.w > 0.0);
    let edge = 1.0 - smoothstep(0.25, 1.15 * view.direction.w, min(edges.x, min(edges.y, edges.z)));
    return vec4f(mix(color, view.wire.rgb, edge * min(1.0, 1.8 * view.wire.w)), s.coverage);
}

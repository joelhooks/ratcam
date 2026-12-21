// Resolved studio colours already include the display transfer curve.
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var<uniform> frame: u32;
@group(0) @binding(3) var lens: sampler;

@vertex fn fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32((i << 1u) & 2u), f32(i & 2u))*2.0-1.0, 0.0, 1.0);
}

// Nearest covered sample, not the average of a strand and the distant room.
// Projection near/far 0.05/50. The second component tracks silhouette coverage.
fn surface(p: vec2i) -> vec2f {
    let d = vec4f(textureLoad(depth,p,0), textureLoad(depth,p,1),
                  textureLoad(depth,p,2), textureLoad(depth,p,3));
    let nearest = min(min(d.x,d.y), min(d.z,d.w));
    let coverage = dot(select(vec4f(0),vec4f(0.25),d < vec4f(1)),vec4f(1));
    return vec2f(2.5/(50.0-49.95*nearest),coverage);
}

// Fixed seed, independent of the actor RNG and of wall time.
fn grain(p: vec2u) -> vec3f {
    var h = 0x54a21c97u ^ (frame*0x9e3779b9u) ^ (p.x*0x85ebca6bu) ^ (p.y*0xc2b2ae35u);
    h = (h ^ (h >> 16u))*0x7feb352du;
    h = (h ^ (h >> 15u))*0x846ca68bu;
    h ^= h >> 16u;
    let n = vec3f(vec3u(h,h >> 8u,h >> 16u) & vec3u(255u))/255.0-0.5;
    return (vec3f(n.x*4.0) + vec3f(n.y,0,n.z)*1.5)/255.0;
}

@fragment fn expose(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(image));
    let uv = pos.xy/size;
    let p = vec2i(pos.xy);
    let center = surface(p);
    // Keep the moving nose, lips and eyes in focus. Paws cross this same band.
    // Whiskers do not write depth; the already defocused room needs only a small kernel.
    let far = smoothstep(5.40,5.98,center.x);
    let near = 1.0-smoothstep(4.25,4.78,center.x);
    let sigma = select(0.34,0.42+0.58*far+0.10*near,center.y > 0.0);
    let step_px = sigma * 1.36 * size.y/288.0;
    var sum = textureLoad(image,p,0).rgb*4.0;
    var total = 4.0;
    for (var i = 0; i < 9; i++) {
        if i == 4 { continue; }
        let delta = vec2i(i%3-1,i/3-1);
        let q = clamp(pos.xy+vec2f(delta)*step_px,vec2f(0.5),size-0.5);
        let tap = surface(vec2i(q));
        let same = 1.0-smoothstep(0.15,0.55,abs(center.x-tap.x));
        let w = select(1.0,2.0,delta.x == 0 || delta.y == 0) * same * (1.0-abs(center.y-tap.y));
        sum += w*textureSampleLevel(image,lens,q/size,0.0).rgb;
        total += w;
    }
    var c = sum/total;
    let y = dot(c,vec3f(0.299,0.587,0.114));
    let mid = smoothstep(0.12,0.36,y)*(1.0-smoothstep(0.42,0.70,y));
    let shoulder = smoothstep(0.59,0.94,y);
    c += center.y * (mid*vec3f(0.056,0.053,0.043)-shoulder*0.076);
    let r = uv-0.5;
    c *= 1.0-0.04*smoothstep(0.12,0.50,dot(r,r));
    return vec4f(c+grain(vec2u(p)),1.0);
}

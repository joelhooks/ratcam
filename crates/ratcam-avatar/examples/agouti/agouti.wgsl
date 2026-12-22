// Right-handed millimetres. +Z faces the camera, which is orthographic.
// The defaults are the standard ball's. A real body brings its own mesh and view.
override ball: bool = true;
override high: f32 = 100.;
override mid: f32 = .8;
override deep: f32 = 120.;
@group(0) @binding(0) var<uniform> view: vec4f;
fn rotate(p: vec3f) -> vec3f {
    return vec3f(p.x*view.w+p.z*view.z,p.y,p.z*view.w-p.x*view.z);
}
fn project(p: vec3f) -> vec4f {
    return vec4f(p.x*view.y/view.x/(.5*high),(p.y-mid)/(.5*high),.5-p.z/deep,1.);
}
const KEY = vec3f(127.,102.,32.);
fn lighting(n: vec3f, p: vec3f) -> vec3f {
    let key = normalize(KEY-p);
    let bounce = normalize(vec3f(-100.,55.,65.)-p);
    let k = max(0.,(dot(n,key)+.46)/1.46);
    let b = max(0.,(dot(n,bounce)+.53)/1.53);
    return vec3f(.204) + 1.38*k*vec3f(1.,.96,.90) + .256*b*vec3f(1.,.90,.81);
}
fn display(linear: vec3f) -> vec3f {
    return pow(linear/(1.+.52*linear), vec3f(1./2.2));
}
@vertex fn plate(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32(i&1u),f32(i>>1u))*2.-1.,1.,1.);
}
fn bare(n: vec3f, p: vec3f) -> vec4f {
    return vec4f(display(vec3f(.042,.03,.022)*lighting(n,p)),1.);
}
struct Back { @builtin(frag_depth) z: f32, @location(0) color: vec4f }
@fragment fn room(@builtin(position) pos: vec4f) -> Back {
    let xy = (pos.xy-view.xy*.5)*vec2f(high,-high)/view.y+vec2f(0.,mid);
    let depth2 = 30.*30.-dot(xy,xy);
    if ball && depth2>0. {
        let p = vec3f(xy,sqrt(depth2));
        return Back(project(p).z,bare(normalize(p),p));
    }
    let floor = 1.-smoothstep(-41.,-16.,xy.y);
    let shadow = (xy-vec2f(-25.,-40.5))/vec2f(32.,4.8);
    let base = vec3f(.576,.545,.518)+.05*xy.x/45.-.05*xy.y/50.;
    // The floor and its shadow are the ball's.
    if !ball { return Back(1.,vec4f(base-vec3f(.1),1.)); }
    let light = base + floor*vec3f(.075,.08,.085)-vec3f(.34,.36,.37)*exp(-dot(shadow,shadow));
    return Back(1.,vec4f(light,1.));
}
// The real body, which hides the hairs behind it.
struct Skin { @builtin(position) clip: vec4f, @location(0) p: vec3f, @location(1) n: vec3f }
@vertex fn body(@location(0) p: vec3f, @location(1) n: vec3f) -> Skin {
    let v = rotate(p);
    return Skin(project(v),v,rotate(n));
}
@fragment fn skin(in: Skin) -> @location(0) vec4f { return bare(normalize(in.n),in.p); }
struct Varying {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(perspective,centroid) pt: vec4f,
    @location(1) tangent: vec3f,
    @location(2) @interpolate(flat) material: vec4f,
    @location(3) @interpolate(perspective,centroid) ink: f32,
    // Skin direction, 30 plus the height above the skin long. On the ball it equals pt.xyz.
    @location(4) @interpolate(perspective,centroid) up: vec3f,
}
// Half the width drawn, and the share of it that is hair. Most fibres are thinner than a
// pixel, so 4 samples catch a varying slice of them and they break into dots. A fibre
// drawn one pixel wide across its minor axis meets every sample once a step; it then
// keeps only its true share of them.
fn width(p: vec4f, t: vec4f, perp: vec2f) -> vec2f {
    let half_width = max(p.w,.030*(1.-smoothstep(.85,1.,t.w)));
    let drawn = max(half_width,.5*max(abs(perp.x),abs(perp.y))*high/view.y);
    return vec2f(drawn,half_width/drawn);
}
fn across(v: vec3f) -> vec2f {
    return vec2f(-v.y,v.x)/max(.0001,length(v.xy));
}
// Only a shortcut: the depth test hides these too.
fn behind(v: vec3f) -> bool { return ball && v.z<0. && dot(v.xy,v.xy)<870.; }
@vertex fn ribbon(@builtin(vertex_index) i:u32, @location(0) a:vec4f, @location(1) b:vec4f,
                  @location(2) ta:vec4f, @location(3) tb:vec4f, @location(4) mat:vec4f,
                  @location(5) oa:vec4f, @location(6) ob:vec4f) -> Varying {
    let far = i>=2u;
    let va = rotate(a.xyz);
    let vb = rotate(b.xyz);
    let da = rotate(ta.xyz);
    let db = rotate(tb.xyz);
    let wa = width(a,ta,across(da));
    let wb = width(b,tb,across(db));
    let v = select(va,vb,far);
    let d = select(da,db,far);
    let w = select(wa,wb,far);
    let t = select(ta.w,tb.w,far);
    let offset = select(-1.,1.,(i&1u)==1u)*across(d)*w.x;
    var clip = project(v+vec3f(offset,0.));
    // Skip what can't show: hidden by the ball, or too thin to keep one sample.
    if (behind(va) && behind(vb)) || 4.*max(wa.y,wb.y)+mat.w<1. { clip = vec4f(2.,2.,2.,1.); }
    return Varying(clip,vec4f(v,t),d,mat,w.y,rotate(select(oa.xyz,ob.xyz,far)));
}
// Root, band and tip per pigment row. Row 0 means the constants below.
@group(0) @binding(2) var<uniform> ramps: array<array<vec4f,3>,64>;
fn agouti(t:f32) -> vec3f {
    return banded(t,vec3f(.0666,.0382,.0222),vec3f(.6514,.4564,.2423),vec3f(.0369,.0242,.0194));
}
fn banded(t:f32, root:vec3f, straw:vec3f, point:vec3f) -> vec3f {
    return mix(mix(root,straw,smoothstep(.445,.515,t)),point,smoothstep(.755,.825,t));
}
struct Fibre { @location(0) color: vec4f, @builtin(sample_mask) samples: u32 }
@fragment fn fibre(in:Varying) -> Fibre {
    let p = in.pt.xyz;
    let n = normalize(in.up);
    let t = clamp(in.pt.w,0.,1.);
    let kind = in.material.x;
    let key = normalize(KEY-p);
    let tangent = normalize(in.tangent);
    let half_dir = normalize(key+vec3f(0.,0.,1.));
    let slope = dot(half_dir,tangent)-.06;
    let sheen = exp2(-40.*slope*slope)*max(.0,dot(n,key)+.3);
    let exit = smoothstep(30.5,35.8,length(in.up));
    var color = mix(vec3f(.091,.061,.041),vec3f(.337,.242,.171),t);
    if kind==1. { color=agouti(t); }
    if kind==2. { color=mix(vec3f(.093,.076,.062),vec3f(.79,.78,.77),smoothstep(.36,.91,t)); }
    if kind==3. { color=vec3f(.7913,.7157,.6105); }
    if kind==4. { color=vec3f(.0612,.0409,.0296); }
    if in.material.z>0. {
        let ramp = ramps[u32(in.material.z)];
        color = select(mix(ramp[0].xyz,ramp[1].xyz,t),banded(t,ramp[0].xyz,ramp[1].xyz,ramp[2].xyz),kind==1.);
    }
    let cover = .13+.87*exit;
    let diffuse = color*lighting(n,p)*in.material.y;
    // Backlit fibres scatter broad, nearly neutral window light across the contour.
    let through = pow(1.-clamp(n.z,0.,1.),2.) * (.045+.20*smoothstep(-.3,.85,n.x+.45*n.y));
    let warm = vec3f(1.,.83,.70);
    let scatter = (.042+.14*exit)*sheen + through;
    let return_light = (.057*smoothstep(-.20,.92,n.x)+.023*smoothstep(.35,.95,n.y))*warm;
    let radiance = diffuse*vec3f(1.08,.94,.88)+scatter*warm+return_light;
    let window = .70+.42*smoothstep(-.78,.85,n.x+n.y*.48);
    let lit = select(cover*radiance*window, color*(.80+.28*max(n.x,0.)), kind>=3.);
    // One order of samples per strand, opposite corners first, so it thins without flicker.
    let order = array<u32,4>(0u,3u,1u,2u);
    let keep = u32(clamp(4.*in.ink+in.material.w,0.,4.));
    let turn = u32(in.material.w*64.);
    var samples = 0u;
    for (var i=0u;i<keep;i++) { samples |= 1u<<order[(i+turn)&3u]; }
    return Fibre(vec4f(display(lit),1.),samples);
}

// Small optical footprint after coverage resolve, independent of the turn.
@group(0) @binding(1) var source: texture_2d<f32>;
@fragment fn lens(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = vec2i(pos.xy);
    let hi = vec2i(textureDimensions(source))-1;
    let x = vec2i(1,0);
    let y = vec2i(0,1);
    let cross = textureLoad(source,max(p-x,vec2i(0)),0)+textureLoad(source,min(p+x,hi),0)
              + textureLoad(source,max(p-y,vec2i(0)),0)+textureLoad(source,min(p+y,hi),0);
    return .68*textureLoad(source,p,0)+.08*cross;
}

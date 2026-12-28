// D39 clear daylight probe. All producers write a single RGBA16F attachment.
// Each reader binds just that table. Entry points are offline alternatives.
struct Frame {
    sun: vec4f,   // altitude (m), sin and cos sun elevation, vertical 3500 m step
    light: vec4f, // 8-point sums at sea level (R,M), then continuous means (R,M)
    view: vec4f,  // width (-1 grid, -2 flight, -3 floor), height, yaw, pitch
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var linear_filter: sampler;
@group(0) @binding(2) var sky: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let tri = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
    return vec4f(tri[i], 0, 1);
}

const PI = 3.14159265359;
const R = vec3f(5.802e-6, 13.558e-6, 33.100e-6);
const M = 3.996e-6;
const O = vec3f(0.650e-6, 1.881e-6, 0.085e-6);
const H = vec2f(8000, 1200);
const K = vec3f(10000, 25000, 40000);
const RAMP = vec3f(1,-2,1) / 15000.;
const CAMERA = 45000.;
const STEP = CAMERA / 16.;
const RA = 3. / (16. * PI);
const MI = 3. * 0.36 / (8. * PI * 2.64 * 0.008);

fn density(h: f32) -> vec3f {
    return vec3f(exp(-vec2f(h)/H), max(0., 1. - abs(h - 25000.)/15000.));
}
fn extinction(d: vec3f) -> vec3f {
    return R*d.x + M*1.11*d.y + O*d.z;
}
fn sun_full(h: f32) -> vec3f {
    var tau = vec3f(0.);
    for (var j = 0u; j < 8u; j++) {
        tau += extinction(density(h + (f32(j)+0.5)*frame.sun.w)) * 3500.;
    }
    return exp(-tau);
}

// For each ozone ramp, sum only the suffix of positive samples.
fn sun_fast(h: f32, d: vec3f) -> vec3f {
    let p = vec3f(h) - K;
    let rise = frame.sun.w;
    let n = clamp(floor(p/max(rise,1e-8) + 8.5), vec3f(0.), vec3f(8.));
    let sum = n * (p + rise*(8. - 0.5*n));
    let ozone = select(clamp(dot(sum,RAMP),0.,8.), 8.*d.z, rise < 1e-8);
    return exp(-3500. * extinction(vec3f(frame.light.xy*d.xy, ozone)));
}

struct Column { a: vec3f, b: vec3f, c: vec3f }
fn discrete(v: f32, fast: bool) -> Column {
    var t = vec3f(1.);
    var a = vec3f(0.);
    var b = vec3f(0.);
    var c = vec3f(0.);
    for (var i = 0u; i < 16u; i++) {
        let h = max(0., frame.sun.x + v*((f32(i)+0.5)*STEP));
        let d = density(h);
        var light: vec3f;
        if fast { light = sun_fast(h,d); } else { light = sun_full(h); }
        a += t*d.x*light;
        b += t*d.y*light;
        c += t*d.x;
        t *= exp(-STEP * extinction(d));
    }
    return Column(a*(STEP*14.*RA)*R, b*(STEP*14.*MI*M), c*(STEP*14.*0.08)*R);
}

// Separate target. Integrate the column densities, then quadrature on the source.
const GL = array<vec2f,12>(
    vec2f(0.0092196828766,0.023587668193), vec2f(0.047941371815,0.053469662998),
    vec2f(0.1150486629,0.080039164272),    vec2f(0.20634102286,0.10158371336),
    vec2f(0.3160842505,0.11674626827),    vec2f(0.43738329574,0.12457352291),
    vec2f(0.56261670426,0.12457352291),   vec2f(0.6839157495,0.11674626827),
    vec2f(0.79365897714,0.10158371336),   vec2f(0.8849513371,0.080039164272),
    vec2f(0.95205862819,0.053469662998),   vec2f(0.99078031712,0.023587668193)
);
fn ozone_mean(low: f32, rise: f32) -> f32 {
    let p = vec3f(low) - K;
    let u = clamp((p+rise)/max(1e-8,rise), vec3f(0.), vec3f(1.));
    let ramp = max(p,vec3f(0.)) + 0.5*rise*u*u;
    return clamp(dot(ramp,RAMP),0.,1.);
}
fn sunlight(h: f32, d: vec2f) -> vec3f {
    let avg = vec3f(d*frame.light.zw, ozone_mean(h,frame.sun.w*8.));
    return exp(-28000.*extinction(avg));
}
fn transmission(h: f32, t: f32, rise: f32, start: vec2f, end: vec2f) -> vec3f {
    let x = rise/H;
    let change = abs(start-end)/max(vec2f(0.0001),x);
    let approx = max(start,end)*(1.-x*(0.5-x/6.));
    let mean = select(change,approx,x < vec2f(0.03125));
    return exp(-t*extinction(vec3f(mean,ozone_mean(min(h,frame.sun.x),rise))));
}
fn continuous(v: f32) -> Column {
    let y = frame.sun.x;
    var span = CAMERA;
    if v < 0. { span = min(span,y/max(-v,1e-12)); }
    let start = density(y).xy;
    var a = vec3f(0.);
    var b = vec3f(0.);
    var c = vec3f(0.);
    for (var i = 0u; i < 12u; i++) {
        let u = GL[i].x;
        let t = span * select(u*u,1.-u*u,v < 0.);
        let weight = 2.*u*span*GL[i].y;
        let h = max(0., y + v*t);
        let d = density(h).xy;
        let light = sunlight(h,d);
        let tr = weight * transmission(h,t,abs(v)*t,start,d);
        a += tr*light*d.x;
        b += tr*light*d.y;
        c += tr*d.x;
    }
    // R8 clamps densities at the ground. The remaining path has constant source.
    if span < CAMERA {
        let tail = CAMERA - span;
        let e = R + vec3f(M*1.11);
        let dt = e*tail;
        let w = select((1.-exp(-dt))/e, tail*(1.-dt*(0.5-dt/6.)), dt < vec3f(0.03125));
        let tr = transmission(0.,span,y,start,vec2f(1.))*w;
        let light = sunlight(0.,vec2f(1.));
        a += tr*light;
        b += tr*light;
        c += tr;
    }
    return Column(a*(14.*RA)*R, b*(14.*MI*M), c*(14.*0.08)*R);
}

fn lobe(c: f32) -> f32 {
    let r = inverseSqrt(1. + 40.*(1.-c));
    return r*r*r;
}
fn radiance(k: Column, c: f32) -> vec3f {
    return k.c + (1.+c*c)*(k.a + k.b*lobe(c));
}

// Large-table controls. The angular variant duplicates the R8 centre placement.
fn angular(p: vec2f, fast: bool) -> vec4f {
    let q = p.y/50.-1.;
    let e = q*abs(q)*(PI*0.48);
    let az = (p.x/200.-0.5)*(2.*PI);
    let c = clamp(cos(e)*cos(az)*frame.sun.z + sin(e)*frame.sun.y,-1.,1.);
    return vec4f(radiance(discrete(sin(e),fast),c),1.);
}
@fragment fn original(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return angular(p.xy,false);
}
@fragment fn fast_sun(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return angular(p.xy,true);
}
fn remapped(p: vec2f, integrate: bool) -> vec4f {
    let z = (p-0.5)/vec2f(199.,99.);
    let r = 2.*z.y-1.;
    var k: Column;
    if integrate { k = continuous(r*abs(r)); } else { k = discrete(r*abs(r),true); }
    return vec4f(radiance(k,1.-2.*z.x*z.x),1.);
}
@fragment fn remap(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return remapped(p.xy,false);
}
@fragment fn air_remap(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return remapped(p.xy,true);
}

// Small tables. Columns include both poles. Each row evaluates its own column.
fn knot(x: f32) -> f32 {
    let r = (2.*(x-0.5))/255.-1.;
    return r*abs(r);
}
@fragment fn abc(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let k = discrete(knot(p.x),true);
    return vec4f(select(select(k.a,k.b,p.y>1.),k.c,p.y>2.),1.);
}
fn rows(k: Column, y: f32) -> vec4f {
    let z = select(k.c+k.a,0.75*(k.c+2.*k.a),y>1.);
    return vec4f(select(z,k.b,y>2.),1.);
}
fn round_half(v: vec4f) -> vec4f {
    return vec4f(unpack2x16float(pack2x16float(v.xy)),unpack2x16float(pack2x16float(v.zw)));
}
@fragment fn dual(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return rows(discrete(knot(p.x),true),p.y);
}
@fragment fn dual_pack(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return round_half(rows(discrete(knot(p.x),true),p.y));
}
// A clamped midpoint changes slope when it reaches the floor. Put the
// 16 breakpoints at columns 0,5,...,75. Only the downward knots depend on y.
fn floor_knot(i: f32) -> f32 {
    if i < 75. { return -frame.sun.x / (STEP*(0.5+i/5.)); }
    if i < 127. { return (i-127.)/52. * frame.sun.x/(STEP*15.5); }
    let r = (i-127.)/128.;
    return r*r;
}
@fragment fn floor_pack(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return round_half(rows(discrete(floor_knot(p.x-0.5),true),p.y));
}
@fragment fn air(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return rows(continuous(knot(p.x)),p.y);
}
@fragment fn air_pack(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return round_half(rows(continuous(knot(p.x)),p.y));
}

// Common directions for the grid, flight and timed pinhole camera.
fn ray(p: vec2f) -> vec3f {
    if frame.view.x < 0. {
        if frame.view.x == -3. {
            let dy = -min(1.,frame.sun.x/(p.y*STEP));
            let dx = sqrt(max(0.,1.-dy*dy));
            let az = (p.x-64.5)*0.002;
            return vec3f(dx*cos(az),dy,dx*sin(az));
        }
        var az = frame.view.z + (p.x-64.)*0.0008;
        var e = frame.view.w + (p.y-20.)*0.0005;
        if frame.view.x == -1. {
            let i = p.x-0.5;
            let j = p.y-0.5;
            az = select((i/191.-0.5)*(2.*PI),(i-224.)*0.001,i>=192.);
            e = clamp(select((j/127.-0.5)*PI,frame.view.w+(j-160.)*0.001,j>=128.),-PI*0.5,PI*0.5);
        }
        return vec3f(cos(e)*cos(az),sin(e),cos(e)*sin(az));
    }
    let uv = (2.*p-frame.view.xy)/frame.view.x;
    let d = normalize(vec3f(1.,-uv.y,uv.x));
    let c = cos(frame.view.z);
    let s = sin(frame.view.z);
    let y = cos(frame.view.w);
    let h = sin(frame.view.w);
    let x = y*d.x-h*d.y;
    return vec3f(x*c-d.z*s,h*d.x+y*d.y,d.z*c+x*s);
}
fn phase(d: vec3f) -> f32 {
    return clamp(dot(d,vec3f(frame.sun.z,frame.sun.y,0.)),-1.,1.);
}
fn sample_table(x: f32, y: f32) -> vec3f {
    return textureSampleLevel(sky,linear_filter,vec2f(x,y),0.).rgb;
}
@fragment fn show_angular(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let d = ray(p.xy);
    let e = asin(clamp(d.y,-1.,1.))/(PI*0.48);
    let x = 0.5 + atan2(d.z,select(d.x,1.,d.x==0. && d.z==0.))/(2.*PI);
    let y = 0.5 + 0.5*sign(e)*sqrt(abs(e));
    return vec4f(sample_table(x,y),1.);
}
@fragment fn show_remap(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let d = ray(p.xy);
    let x = sqrt(0.5*(1.-phase(d)));
    let y = 0.5 + 0.5*sign(d.y)*sqrt(abs(d.y));
    return vec4f(sample_table((0.5+199.*x)/200.,(0.5+99.*y)/100.),1.);
}
fn elev(v: f32) -> f32 {
    return (127.5*sign(v)*sqrt(abs(v))+128.)/256.;
}
@fragment fn show_abc(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let d = ray(p.xy);
    let x = elev(d.y);
    let k = Column(sample_table(x,0.5/3.),sample_table(x,1.5/3.),sample_table(x,2.5/3.));
    return vec4f(radiance(k,phase(d)),1.);
}
fn read_dual(x: f32, d: vec3f) -> vec4f {
    let c = phase(d);
    let u = c*c;
    let t = 4.*u/(3.+u);
    let base = sample_table(x,(0.5+t)/3.);
    let b = sample_table(x,2.5/3.);
    return vec4f(base*(1.+u/3.) + b*((1.+u)*lobe(c)),1.);
}
@fragment fn show_dual(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let d = ray(p.xy);
    return read_dual(elev(d.y),d);
}
@fragment fn show_floor(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let d = ray(p.xy);
    let slope = max(-d.y,0.) * STEP / max(frame.sun.x,1e-8);
    let below = 5.*(1./max(slope,1./15.5)-0.5);
    let down = select(127.-(52.*15.5)*slope,max(0.,below),slope > 1./15.5);
    let i = select(down,127.+128.*sqrt(max(d.y,0.)),d.y >= 0.);
    return read_dual((i+0.5)/256.,d);
}

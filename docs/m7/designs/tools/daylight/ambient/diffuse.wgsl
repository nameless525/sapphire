// One disjoint entry per experimental arm. Only sh carries coefficients.
// frame.xy converts pixel locations to octahedral coordinates, zw is the sun axis.
@group(0) @binding(0) var<uniform> sh: array<vec4f, 7>;
@group(0) @binding(1) var<uniform> frame: vec4f;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let tri = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
    return vec4f(tri[i],0,1);
}
fn normal(p: vec2f) -> vec3f {
    let q = (p-0.5)*frame.xy-1.;
    let y = 1.-abs(q.x)-abs(q.y);
    let xz = select(q,q+sign(q)*y,y<0.);
    return normalize(vec3f(xz.x,y,xz.y));
}

// Nine weights per color, stored channel-major. sh[6].w is padding.
fn apply(a: vec4f, b: vec4f, c: f32) -> vec4f {
    let red = dot(sh[0],a) + dot(sh[1],b) + sh[2].x*c;
    let green = dot(vec4f(sh[2].yzw,sh[3].x),a) + dot(vec4f(sh[3].yzw,sh[4].x),b) + sh[4].y*c;
    let blue = dot(vec4f(sh[4].zw,sh[5].xy),a) + dot(vec4f(sh[5].zw,sh[6].xy),b) + sh[6].z*c;
    return vec4f(red,green,blue,1.);
}
@fragment fn world_l2(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let n = normal(p.xy);
    return apply(vec4f(1.,n),vec4f(n.x*n.x,n.y*n.y,n.x*n.y,n.x*n.z),n.y*n.z);
}
@fragment fn sun_l2(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let n = normal(p.xy);
    let x = dot(n.xz,frame.zw);
    let y = n.y;
    return apply(vec4f(1.,x,y,x*x),vec4f(y*y,x*y,0.,0.),0.);
}
fn high(x: f32, y: f32, f: f32, g: f32) -> vec4f {
    let t = y*y;
    let p4 = (3.+t*(-30.+35.*t))*0.125;
    let d = x*(y*(7.*t-3.)-4.*g);
    let e = (2.*x*x+t-1.)*(7.*t-1.);
    return apply(vec4f(1.-f,x*(1.+g),y+f,x*x),vec4f(t-f,x*(y-g),p4-f,d),e);
}
@fragment fn low_orders(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let n = normal(p.xy);
    return high(dot(n.xz,frame.zw),n.y,0.,0.);
}
fn correction(y: f32) -> vec2f {
    let t = y*y;
    let u = t-1.;
    let t2 = t*t;
    let t4 = t2*t2;
    let t8 = t4*t4;
    let f = t*(1.+u*(13.5+u*(37.125+u*26.8125)));
    let g = y*(t8*t8)*(1.+u*(20.5+u*(20.5*21.5/6.)));
    return vec2f(f,g);
}
@fragment fn endpoint(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let n = normal(p.xy);
    let fg = correction(n.y);
    return high(dot(n.xz,frame.zw),n.y,fg.x,fg.y);
}
@fragment fn rebased(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let n = normal(p.xy);
    let x = dot(n.xz,frame.zw);
    let y = n.y;
    let fg = correction(y);
    let a = vec4f(1.-fg.x,x*(1.+fg.y),1.+y,x*x);
    let b = vec4f(1.,x,y*y,x*y);
    let u = y*y-1.;
    return apply(a,b*vec4f(u,1.+y,u,u),x*x*u);
}
@fragment fn monomial(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let n = normal(p.xy);
    let x = dot(n.xz,frame.zw);
    let y = n.y;
    let t = y*y;
    return apply(vec4f(1.,x,y,x*x),vec4f(t,x*y,t*t,x*y*t),x*x*t);
}

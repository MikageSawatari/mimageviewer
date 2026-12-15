// Encoded sRGB, premultiplied source. Never bind an sRGB texture here.
struct Vertex { @builtin(position) position: vec4<f32> };
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> Vertex {
    var triangle = array<vec2<f32>,3>(vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.));
    var v: Vertex; v.position = vec4(triangle[i],0.,1.); return v;
}
struct Layer {
    // kind, mask array index (-1 = constant), mask constant, enabled
    header: vec4<f32>,
    // amplitude pixels (jiggle: ratio), grain/wavelength pixels, extra, extra
    params: vec4<f32>,
    // sin(theta), cos(theta), cycle phase, line-boil drawing
    time: vec4<f32>,
    bounds: vec4<f32>,
    // direction xy, distance field index, flow field index
    field: vec4<f32>,
    // turbulence circle xy / jiggle anchor xy; jiggle normal xy
    aux: vec4<f32>,
    centers: array<vec4<f32>,4>,
};
struct Frame {
    paint: vec4<f32>, crop: vec4<f32>,
    // work width,height,short edge, layer count
    work: vec4<f32>, underlay: vec4<f32>,
    // freeze array index, freeze constant, unused, unused
    freeze: vec4<f32>, layers: array<Layer,8>, editing: vec4<f32>,
};
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var masks: texture_2d_array<f32>;
@group(0) @binding(2) var flows: texture_2d_array<f32>;
@group(0) @binding(3) var distances: texture_2d_array<f32>;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var<uniform> frame: Frame;
@group(0) @binding(6) var stroke_preview_0: texture_2d<f32>;
@group(0) @binding(7) var stroke_preview_1: texture_2d<f32>;
@group(0) @binding(8) var stroke_preview_2: texture_2d<f32>;
@group(0) @binding(9) var stroke_preview_3: texture_2d<f32>;
@group(0) @binding(10) var stroke_preview_4: texture_2d<f32>;
@group(0) @binding(11) var stroke_preview_5: texture_2d<f32>;
@group(0) @binding(12) var stroke_preview_6: texture_2d<f32>;
@group(0) @binding(13) var stroke_preview_7: texture_2d<f32>;
@group(0) @binding(14) var stroke_preview_8: texture_2d<f32>;
const TAU: f32 = 6.283185307179586;
fn hash4(p: vec4<f32>) -> f32 {
    return fract(sin(dot(p,vec4(127.1,311.7,74.7,269.5)))*43758.5453);
}
fn noise2(p: vec2<f32>, seed: f32) -> f32 {
    // Flow seeds are folded to 0..1023 in Rust before conversion to f32, so
    // hash4's dot product retains the contribution from each spatial cell.
    let cell=floor(p); let f=fract(p); let u=f*f*(3.-2.*f);
    let a=hash4(vec4(cell,seed,0.));
    let b=hash4(vec4(cell+vec2(1.,0.),seed,0.));
    let c=hash4(vec4(cell+vec2(0.,1.),seed,0.));
    let d=hash4(vec4(cell+vec2(1.,1.),seed,0.));
    return mix(mix(a,b,u.x),mix(c,d,u.x),u.y)*2.-1.;
}
fn fbm2(p: vec2<f32>) -> f32 {
    return (noise2(p,0.)+.5*noise2(p*2.+vec2(19.1,7.3),11.7))/1.5;
}
fn noise4(p: vec4<f32>) -> f32 {
    let cell=floor(p); let f=fract(p); let u=f*f*(3.-2.*f);
    var value=0.;
    for(var i=0u;i<16u;i+=1u) {
        let b=vec4(f32(i&1u),f32((i>>1u)&1u),f32((i>>2u)&1u),f32((i>>3u)&1u));
        let w=mix(vec4(1.)-u,u,b);
        value+=hash4(cell+b)*w.x*w.y*w.z*w.w;
    }
    return value*2.-1.;
}
fn fbm(p: vec4<f32>) -> f32 {
    return (noise4(p)+.5*noise4(p*2.+vec4(19.1,7.3,11.7,5.9)))/1.5;
}
fn mask_at(index: f32, constant: f32, p: vec2<f32>) -> f32 {
    if index<=-2. {
        switch i32(-index-2.) {
            case 0: {return textureSampleLevel(stroke_preview_0,linear_sampler,p,0.).r;}
            case 1: {return textureSampleLevel(stroke_preview_1,linear_sampler,p,0.).r;}
            case 2: {return textureSampleLevel(stroke_preview_2,linear_sampler,p,0.).r;}
            case 3: {return textureSampleLevel(stroke_preview_3,linear_sampler,p,0.).r;}
            case 4: {return textureSampleLevel(stroke_preview_4,linear_sampler,p,0.).r;}
            case 5: {return textureSampleLevel(stroke_preview_5,linear_sampler,p,0.).r;}
            case 6: {return textureSampleLevel(stroke_preview_6,linear_sampler,p,0.).r;}
            case 7: {return textureSampleLevel(stroke_preview_7,linear_sampler,p,0.).r;}
            case 8: {return textureSampleLevel(stroke_preview_8,linear_sampler,p,0.).r;}
            default: {return constant;}
        }
    }
    if index<0. {return constant;}
    return textureSampleLevel(masks,linear_sampler,p,i32(index),0.).r;
}
fn sample_source(p: vec2<f32>) -> vec4<f32> {
    // Clamp to texel centers, including camera at the image boundary.
    let half_pixel=.5/frame.work.xy;
    return textureSampleLevel(source,linear_sampler,clamp(p,half_pixel,vec2(1.)-half_pixel),0.);
}
fn displacement(layer: Layer, p: vec2<f32>) -> vec2<f32> {
    let kind=u32(layer.header.x); let a=layer.params.x;
    let xy=p*frame.work.xy;
    if kind==1u {
        let offset=vec2(17.17,39.31)*layer.time.w;
        let n=xy/layer.params.y+offset;
        return a*vec2(fbm2(n),fbm2(n+vec2(27.4,13.1)));
    }
    if kind==2u {
        let root=layer.aux.xy; let normal=layer.aux.zw;
        let tangent=vec2(-normal.y,normal.x); let delta=xy-root;
        let u=dot(delta,tangent); let v=dot(delta,normal);
        if layer.params.z>.5 {
            let h=clamp(v/max(layer.params.w,1.),0.,1.);
            return tangent*(a*frame.work.z*h*h*layer.time.x);
        }
        let sn=1.+a*layer.time.x; let st=inverseSqrt(sn);
        let sample_pixel=root+tangent*u/st+normal*v/sn;
        return xy-sample_pixel;
    }
    if kind==3u {
        if layer.field.z<0. {return vec2(0.);}
        let rho=textureSampleLevel(distances,linear_sampler,p,i32(layer.field.z),0.).r;
        let lag=TAU*rho/layer.params.y;
        // sin(theta-lag), time-only sin/cos are prepared in Rust.
        let wave=layer.time.x*cos(lag)-layer.time.y*sin(lag);
        return a*pow(rho,layer.params.z)*wave*layer.field.xy;
    }
    if kind==4u {
        let n=xy/layer.params.y;
        return a*vec2(fbm(vec4(n,layer.aux.xy)),fbm(vec4(n+vec2(27.4,13.1),layer.aux.xy)));
    }
    if kind==5u {
        var d=vec2(0.);
        for(var i=0u;i<u32(layer.params.w);i+=1u) {
            let delta=xy-layer.centers[i].xy; let r=length(delta);
            if r>.0001 {
                let near=smoothstep(0.,max(layer.params.y*.05,.001),r);
                let fall=1.-smoothstep(0.,layer.params.z,r);
                let angle=TAU*r/layer.params.y;
                let wave=sin(angle)*layer.time.y-cos(angle)*layer.time.x;
                d+=a*wave*delta/r*fall*near;
            }
        }
        return d;
    }
    return vec2(0.);
}
@fragment fn fs_main(v: Vertex) -> @location(0) vec4<f32> {
    let q=(v.position.xy-frame.paint.xy)/frame.paint.zw;
    if any(q<vec2(0.)) || any(q>vec2(1.)) {discard;}
    let p=mix(frame.crop.xy,frame.crop.zw,q);
    let moving=1.-mask_at(frame.freeze.x,frame.freeze.y,p);
    var delta=vec2(0.);
    for(var i=0u;i<u32(frame.work.w);i+=1u) {
        let l=frame.layers[i];
        if l.header.w>.5 && l.header.x<6. {
            delta+=moving*mask_at(l.header.y,l.header.z,p)*displacement(l,p)/frame.work.xy;
        }
    }
    var total=0.; var flow_color=vec4(0.);
    for(var i=0u;i<u32(frame.work.w);i+=1u) {
        let l=frame.layers[i];
        if l.header.w>.5 && l.header.x==6. && l.field.w>=0. {
            let weight=moving*mask_at(l.header.y,l.header.z,p);
            let field=textureSampleLevel(flows,linear_sampler,p,i32(l.field.w),0.).rg;
            var eta=0.;
            if l.params.y>.5 {
                eta=.5+.5*noise2(p*8.,l.params.z);
            }
            // Spatial eta must enter BOTH phases and their weights.
            let f1=fract(l.time.z+eta); let f2=fract(f1+.5);
            let w1=1.-abs(2.*f1-1.); let w2=1.-abs(2.*f2-1.);
            let direction=field*l.params.x/frame.work.xy;
            let c=w1*sample_source(p-delta-direction*(f1-.5))
                +w2*sample_source(p-delta-direction*(f2-.5));
            total+=weight; flow_color+=weight*c;
        }
    }
    let c=(1.-min(total,1.))*sample_source(p-delta)+flow_color/max(total,1.);
    var opaque=c.rgb+frame.underlay.rgb*(1.-c.a);
    var overlay=0.;
    if frame.editing.y == -2. {overlay=mask_at(frame.freeze.x,frame.freeze.y,p);}
    if frame.editing.y>=0. && frame.editing.y<frame.work.w {
        let i=u32(frame.editing.y); let l=frame.layers[i];
        overlay=mask_at(l.header.y,l.header.z,p);
    }
    opaque=mix(opaque,vec3(.25,.65,1.),clamp(overlay,0.,1.)*.3);
    // Stage D: apply color/light layers here, then particles, in encoded sRGB.
    return vec4(clamp(opaque,vec3(0.),vec3(1.)),1.);
}

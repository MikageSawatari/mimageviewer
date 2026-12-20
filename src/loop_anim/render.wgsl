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
    // Stage D reuses these slots: particles seed lo16/cycles/whole turns/hi16.
    centers: array<vec4<f32>,4>,
};
struct Frame {
    paint: vec4<f32>, crop: vec4<f32>,
    // work width,height,short edge, layer count
    work: vec4<f32>, underlay: vec4<f32>,
    // freeze array index, freeze constant, displacement enabled, unused
    freeze: vec4<f32>, layers: array<Layer,8>, editing: vec4<f32>,
    overlay_base: vec4<f32>, overlay_edge: vec4<f32>,
    // x: physical pixels per egui point; remaining elements reserved.
    overlay_metrics: vec4<f32>,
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
fn lattice_random4(cell: vec4<i32>) -> f32 {
    // Integer corner identities must agree across adjacent cell queries.
    let xy=hash_u32(hash_u32(bitcast<u32>(cell.x))^bitcast<u32>(cell.y));
    let xyz=hash_u32(xy^bitcast<u32>(cell.z));
    return f32(hash_u32(xyz^bitcast<u32>(cell.w))>>8u)/16777216.;
}
fn noise2(p: vec2<f32>, seed: f32) -> f32 {
    // Form shared corners in integer space before mixing the folded seed.
    // This avoids floating-point dot/sin reassociation changing corner values.
    let cell=vec2<i32>(floor(p)); let f=fract(p); let u=f*f*(3.-2.*f);
    let s=u32(seed);
    let a=cell_random(cell,s,0u);
    let b=cell_random(cell+vec2<i32>(1,0),s,0u);
    let c=cell_random(cell+vec2<i32>(0,1),s,0u);
    let d=cell_random(cell+vec2<i32>(1,1),s,0u);
    return mix(mix(a,b,u.x),mix(c,d,u.x),u.y)*2.-1.;
}
fn fbm2(p: vec2<f32>) -> f32 {
    return (noise2(p,0.)+.5*noise2(p*2.+vec2(19.1,7.3),11.))/1.5;
}
fn noise4(p: vec4<f32>) -> f32 {
    let cell=vec4<i32>(floor(p)); let f=fract(p); let u=f*f*(3.-2.*f);
    var value=0.;
    for(var i=0u;i<16u;i+=1u) {
        let b=vec4<i32>(i32(i&1u),i32((i>>1u)&1u),i32((i>>2u)&1u),i32((i>>3u)&1u));
        let w=mix(vec4(1.)-u,u,vec4<f32>(b));
        value+=lattice_random4(cell+b)*w.x*w.y*w.z*w.w;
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
// Integer hashes keep all seed bits and are stable across adjacent tile queries.
fn hash_u32(value: u32) -> u32 {
    var h=value; h=(h^(h>>16u))*0x7feb352du;
    h=(h^(h>>15u))*0x846ca68bu; return h^(h>>16u);
}
fn cell_random(cell: vec2<i32>, seed: u32, stream: u32) -> f32 {
    // Mix each component before the next so y==seed cannot cancel a whole row.
    let xy=hash_u32(hash_u32(bitcast<u32>(cell.x))^bitcast<u32>(cell.y));
    let seeded=hash_u32(xy^seed);
    let h=hash_u32(seeded^stream);
    return f32(h>>8u)/16777216.;
}
fn seed_u32(halves: vec2<f32>) -> u32 {
    return (u32(halves.y)<<16u)|u32(halves.x);
}
fn sparkle(layer: Layer, p: vec2<f32>) -> vec3<f32> {
    let grid=layer.params.y; let reach=min(layer.params.w,grid);
    if reach<=0. || layer.params.x<=0. {return vec3(0.);}
    let xy=p*frame.work.xy; let cell=vec2<i32>(floor(xy/grid));
    let seed=seed_u32(layer.field.yz); var light=vec3(0.);
    for(var y=-1;y<=1;y+=1) {for(var x=-1;x<=1;x+=1) {
        let neighbor=cell+vec2(x,y);
        let point=(vec2<f32>(neighbor)+vec2(cell_random(neighbor,seed,0u),cell_random(neighbor,seed,1u)))*grid;
        if any(point<vec2(0.)) || any(point>=frame.work.xy) {continue;}
        let d=xy-point; let r=length(d);
        if r>=reach {continue;}
        // Sample the original material over the document underlay, as for the
        // base image. Never use animated color or a CPU threshold field.
        let material=sample_source(point/frame.work.xy);
        let rgb=material.rgb+frame.underlay.rgb*(1.-material.a);
        if dot(rgb,vec3(.2126,.7152,.0722))<layer.params.z {continue;}
        let phase=fract(layer.time.z+cell_random(neighbor,seed,2u));
        let pulse=pow(max(0.,sin(.5*TAU*phase)),4.);
        let thin=max(reach*.07,.15);
        let diagonal=min(abs(d.x-d.y),abs(d.x+d.y))*.70710678;
        let line=min(min(abs(d.x),abs(d.y)),diagonal);
        let star=(1.-smoothstep(0.,thin,line))*(1.-smoothstep(0.,reach,r));
        var color=vec3(1.); if layer.field.x>.5 {color=rgb;}
        light+=color*layer.params.x*pulse*star;
    }}
    return light;
}
fn sweep_band(layer: Layer, p: vec2<f32>) -> f32 {
    let extent=frame.work.xy*layer.field.xy;
    let low=min(0.,extent.x)+min(0.,extent.y);
    let high=max(0.,extent.x)+max(0.,extent.y);
    let half_width=layer.params.y*.5; let soft=layer.params.z;
    let margin=half_width+soft;
    let center=layer.time.z*(high-low+2.*margin)-margin;
    let d=abs(dot(p*frame.work.xy,layer.field.xy)-low-center);
    if d>=margin {return 0.;}
    if soft<=0. {return 1.;}
    return 1.-smoothstep(half_width,margin,d);
}
fn hue_rotate(color: vec3<f32>, layer: Layer) -> vec3<f32> {
    var angle=layer.params.x*layer.time.x;
    if layer.params.y>.5 {angle=TAU*layer.time.z;}
    // Rotate in a luminance/chroma basis. Neutral colors stay neutral and the
    // .2126/.7152/.0722 luminance is invariant before/after gamut mapping.
    let weights=vec3(.2126,.7152,.0722); let luma=dot(color,weights);
    let chroma=color-vec3(luma);
    let uv=vec2(chroma.r,chroma.b);
    let rotated=vec2(uv.x*cos(angle)-uv.y*sin(angle),uv.x*sin(angle)+uv.y*cos(angle));
    var c=vec3(rotated.x,-(weights.x*rotated.x+weights.z*rotated.y)/weights.y,rotated.y);
    if layer.params.z>.5 && dot(c,c)>.0000001 {
        // Saturation here is distance from the neutral color of equal luma.
        c*=length(chroma)/length(c);
    }
    // A single chroma scale keeps luminance and hue when the rotated color is
    // outside RGB; clipping channels independently would change both.
    var scale=1.;
    for(var channel=0u;channel<3u;channel+=1u) {
        if c[channel]>0. {scale=min(scale,(1.-luma)/c[channel]);}
        if c[channel]<0. {scale=min(scale,-luma/c[channel]);}
    }
    return vec3(luma)+c*scale;
}
fn color_light(color: vec3<f32>, layer: Layer, p: vec2<f32>, mask: f32) -> vec3<f32> {
    if mask<=0. {return color;}
    let kind=u32(layer.header.x);
    if kind==7u {
        var wave=layer.time.x;
        if layer.params.y>.5 {wave=pow(max(0.,layer.time.x),8.);}
        return clamp(color*(1.+mask*layer.params.x*wave),vec3(0.),vec3(1.));
    }
    if kind==8u {return min(color+mask*sparkle(layer,p),vec3(1.));}
    if kind==9u {
        let light=clamp(mask*layer.params.x*sweep_band(layer,p)*layer.aux.rgb,vec3(0.),vec3(1.));
        if layer.params.w>.5 {return vec3(1.)-(vec3(1.)-color)*(vec3(1.)-light);}
        return min(color+light,vec3(1.));
    }
    if kind==10u {return mix(color,hue_rotate(color,layer),mask);}
    return color;
}
fn particle_envelope(age: f32) -> f32 {
    let s=sin(.5*TAU*age);
    return s*s;
}
fn particle_over(color: vec3<f32>, layer: Layer, p: vec2<f32>, mask: f32) -> vec3<f32> {
    if mask<=0. {return color;}
    let tile=layer.params.w; let xy=p*frame.work.xy;
    let cell=vec2<i32>(floor(xy/tile)); let direction=layer.field.xy;
    let normal=vec2(-direction.y,direction.x);
    let seed=seed_u32(layer.centers[0].xw);
    let cycles=layer.centers[0].y; let turns=layer.centers[0].z;
    var result=color;
    for(var y=-1;y<=1;y+=1) {for(var x=-1;x<=1;x+=1) {
        let neighbor=cell+vec2(x,y);
        for(var i=0u;i<4u;i+=1u) {
            let particle_seed=hash_u32(seed+i*0x9e3779b9u);
            let offset=cell_random(neighbor,particle_seed,0u);
            let age=fract(turns+offset);
            let generation=u32(floor(turns+offset))%u32(cycles);
            let birth_seed=hash_u32(particle_seed+generation);
            let birth=(vec2<f32>(neighbor)+vec2(cell_random(neighbor,birth_seed,1u),cell_random(neighbor,birth_seed,2u)))*tile;
            var center=birth+direction*layer.params.y*age;
            if layer.field.w==1. {center+=normal*layer.params.z*age*sin(TAU*age);}
            let d=xy-center; let size=layer.params.x;
            var shape=0.;
            if layer.field.w==0. {
                let width=size*.07;
                let along=clamp(dot(d,direction),-max(size*.5-width,0.),max(size*.5-width,0.));
                shape=1.-smoothstep(0.,width,length(d-direction*along));
            } else {shape=1.-smoothstep(0.,size,length(d));}
            var envelope=particle_envelope(age);
            if layer.field.w==2. {envelope*=.5+.5*sin(TAU*age);}
            let alpha=clamp(mask*layer.aux.w*envelope*shape,0.,1.);
            // Explicit PM-over of the particle onto an opaque encoded-sRGB base.
            result=layer.aux.rgb*alpha+result*(1.-alpha);
        }
    }}
    return result;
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
fn flow_sample_permission(layer: Layer, p: vec2<f32>) -> f32 {
    let moving=1.-mask_at(frame.freeze.x,frame.freeze.y,p)*frame.freeze.z;
    return moving*mask_at(layer.header.y,layer.header.z,p);
}
struct FlowSourceSample { weighted_color: vec4<f32>, permission: f32 };
fn flow_source_sample(layer: Layer, p: vec2<f32>) -> FlowSourceSample {
    // Match sample_source's texel-center clamp, but filter color and permission
    // together. A forbidden texel never contributes color to the footprint.
    let half_pixel=.5/frame.work.xy;
    let pixel=clamp(p,half_pixel,vec2(1.)-half_pixel)*frame.work.xy-.5;
    let origin=vec2<i32>(floor(pixel)); let f=fract(pixel);
    var result=FlowSourceSample(vec4(0.),0.);
    for(var y=0;y<2;y+=1) {
        for(var x=0;x<2;x+=1) {
            let index=clamp(origin+vec2(x,y),vec2(0),vec2<i32>(frame.work.xy)-vec2(1));
            let center=(vec2<f32>(index)+.5)/frame.work.xy;
            let permission=flow_sample_permission(layer,center);
            let b=select(1.-f.x,f.x,x==1)*select(1.-f.y,f.y,y==1);
            result.weighted_color+=b*permission*textureLoad(source,index,0);
            result.permission+=b*permission;
        }
    }
    return result;
}
fn flow_phase_color(sample: FlowSourceSample, destination: f32, base: vec4<f32>) -> vec4<f32> {
    let denominator=max(destination,.000001);
    let ratio=clamp(sample.permission/denominator,0.,1.);
    // Equivalent to ratio*(weighted_color/permission)+(1-ratio)*base.
    // This fused form also handles a wholly forbidden footprint without 0/0.
    return sample.weighted_color/max(sample.permission,denominator)+(1.-ratio)*base;
}
@fragment fn fs_main(v: Vertex) -> @location(0) vec4<f32> {
    let q=(v.position.xy-frame.paint.xy)/frame.paint.zw;
    if any(q<vec2(0.)) || any(q>vec2(1.)) {discard;}
    let p=mix(frame.crop.xy,frame.crop.zw,q);
    let moving=1.-mask_at(frame.freeze.x,frame.freeze.y,p)*frame.freeze.z;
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
            let direction=field*l.params.x/frame.work.xy;
            let q1=p-delta-direction*(f1-.5); let q2=p-delta-direction*(f2-.5);
            let w1=1.-abs(2.*f1-1.); let w2=1.-abs(2.*f2-1.);
            let base=sample_source(p-delta);
            let c=w1*flow_phase_color(flow_source_sample(l,q1),weight,base)
                +w2*flow_phase_color(flow_source_sample(l,q2),weight,base);
            total+=weight; flow_color+=weight*c;
        }
    }
    let c=(1.-min(total,1.))*sample_source(p-delta)+flow_color/max(total,1.);
    var opaque=c.rgb+frame.underlay.rgb*(1.-c.a);
    // The document is in UI order: upper rows are composited later. Freeze is
    // deliberately absent from color/light and particle masks.
    for(var n=u32(frame.work.w);n>0u;n-=1u) {
        let l=frame.layers[n-1u];
        if l.header.w>.5 && l.header.x>=7. && l.header.x<=10. {
            opaque=color_light(opaque,l,p,mask_at(l.header.y,l.header.z,p));
        }
    }
    for(var n=u32(frame.work.w);n>0u;n-=1u) {
        let l=frame.layers[n-1u];
        if l.header.w>.5 && l.header.x==11. {
            opaque=particle_over(opaque,l,p,mask_at(l.header.y,l.header.z,p));
        }
    }
    // Only the selected editing mask incurs the four extra samples.
    if frame.editing.y == -2. || (frame.editing.y>=0. && frame.editing.y<frame.work.w) {
        var selector=frame.freeze.xy;
        if frame.editing.y>=0. {
            selector=frame.layers[u32(frame.editing.y)].header.yz;
        }
        let overlay=mask_at(selector.x,selector.y,p);
        opaque=mix(opaque,frame.overlay_base.rgb,clamp(overlay,0.,1.)*frame.overlay_base.a);
        // Differences over one logical screen pixel avoid derivative
        // uniformity requirements after the effect branches above.
        let step=vec2(max(frame.overlay_metrics.x,.001))/frame.paint.zw;
        let left=mask_at(selector.x,selector.y,p-vec2(step.x,0.));
        let right=mask_at(selector.x,selector.y,p+vec2(step.x,0.));
        let top=mask_at(selector.x,selector.y,p-vec2(0.,step.y));
        let bottom=mask_at(selector.x,selector.y,p+vec2(0.,step.y));
        // Per-logical-pixel one-sided slopes cover hard interpolated steps
        // whose center lies beyond the transition ramp.
        let sided=vec2(max(abs(right-overlay),abs(overlay-left)),max(abs(bottom-overlay),abs(overlay-top)));
        let gradient=length(sided);
        if gradient>0.000001 {
            let distance=abs(overlay-.5)/gradient;
            // 2 logical pixels wide, with a half-pixel antialias fringe.
            let edge=1.-smoothstep(1.,1.5,distance);
            opaque=mix(opaque,frame.overlay_edge.rgb,edge*frame.overlay_edge.a);
        }
    }
    return vec4(clamp(opaque,vec3(0.),vec3(1.)),1.);
}

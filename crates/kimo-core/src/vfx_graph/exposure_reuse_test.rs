use super::*;
use serde_json::json;
use std::cell::Cell;
fn graph()->program::Program{
    let g=parse_graph(&json!({"nodes":[
        {"id":"ink","type":"shape","params":{"shape":"rect","w":0.35,"h":0.8,"cx":0.4,"cy":0.5,"feather":0.025,"color":[1.7,-0.2,0.55]}},
        {"id":"move","type":"affine","inputs":{"source":"ink"},"params":{"x":{"base":0,"keys":[{"t":0,"v":-3},{"t":1,"v":4}]}}},
        {"id":"light","type":"bloom","inputs":{"source":"move"},"params":{"threshold":0.75,"levels":3,"intensity":0.5}},
        {"id":"mix","type":"alpha_composite","inputs":{"source":"light","backdrop":"__frame__"},"params":{"op":"source_over","space":"native","source_opacity":0.7}},
        {"id":"out","type":"exposure","inputs":{"source":"mix"},"params":{"duration":1.0,"samples":64,"phase":0,"curve":"gaussian"}}
    ],"output":"out"})).unwrap();
    program::Program::compile(&g,&validate(&g).unwrap()).unwrap()
}
fn bits(f:&Frame)->Vec<u32>{f.d.iter().map(|v|v.to_bits()).collect()}
#[test]
fn equal_clock_reuse_preserves_exact_accumulation_and_real_graph_invocations(){
    let p=graph();
    assert!(p.repeatable_at_same_clock());
    let mut source=Frame::new(31,19);
    for (i,c) in source.d.chunks_exact_mut(4).enumerate(){
        c.copy_from_slice(&[-0.19,1.18,(i%13) as f32/11.,(i%17) as f32/16.]);
    }
    let mut held=crate::keyframe::Prop::new(0.);
    held.set_key(0.,0.25,crate::keyframe::Ease::Hold);
    held.set_key(0.5,0.75,crate::keyframe::Ease::Hold);
    held.set_key(1.,0.75,crate::keyframe::Ease::Linear);
    let mut env=Params::new();env.insert("graph_time".into(),held);
    for (current,managed) in [(false,false),(true,false),(true,true)]{
        let _q=crate::quality::enter_frame(current,source.h,managed,0);
        for (clock,duration,expected) in [
            (program::Clock::Local,0.,1),
            (program::Clock::Effect(&env),1.,2),
            (program::Clock::Local,1.,64),
        ]{
            for curve in [crate::shutter::Curve::Box,crate::shutter::Curve::Gaussian]{
                let samples=crate::shutter::weighted_midpoints(0.,duration,64,&curve);
                let run=|reuse|{
                    let calls=Cell::new(0);
                    let evaluate=|t|{
                        calls.set(calls.get()+1);
                        super::evaluate(&p.plan,p.uses.iter().map(|(k,v)|(k.as_str(),*v)).collect(),&p.output,
                            &source,None,None,t,None,None,5,true)
                    };
                    let encoded=crate::quality::encoded();
                    let out=if reuse{
                        integrate_exposure(source.w,source.h,encoded,&samples,0.,&clock,true,evaluate).unwrap()
                    }else{
                        // Literal pre-change accumulation oracle: render every
                        // original nonzero sample, exactly in original order.
                        let mut acc=Frame::new(source.w,source.h);
                        for &(dt,weight) in &samples{
                            if weight==0.{continue;}
                            let frame=evaluate(clock.at(dt).unwrap()).unwrap();
                            for (dst,pixel) in acc.d.chunks_exact_mut(4).zip(frame.d.chunks_exact(4)){
                                let a=weight as f32*pixel[3];
                                for j in 0..3{dst[j]+=composite::decode(pixel[j],encoded)*a;}
                                dst[3]+=a;
                            }
                            crate::effects::recycle(frame.d);
                        }
                        for pixel in acc.d.chunks_exact_mut(4){
                            if pixel[3]>0.{
                                for j in 0..3{pixel[j]=composite::encode(pixel[j]/pixel[3],encoded);}
                                pixel[3]=pixel[3].min(1.);
                            }
                        }
                        acc
                    };
                    (bits(&out),calls.get())
                };
                let (old,n)=run(false);
                let (new,m)=run(true);
                assert_eq!(n,64);assert_eq!(m,expected);
                assert_eq!(old,new,"unexpected changed shutter output: {current}/{managed}, {duration}, {curve:?}");
                eprintln!("ACTUAL graph evaluator calls {n} -> {m}; exact {} RGBA f32 values",new.len());
            }
        }
    }
    // This is not a stale cache across render calls: different external
    // pictures must rerender even when all shutter times map to the same key.
    let mut changed=source.clone_using_pool();changed.d[16*4]=0.99;
    let a=p.render(&source,None,0.,5,program::Clock::Effect(&env)).unwrap();
    let b=p.render(&changed,None,0.,5,program::Clock::Effect(&env)).unwrap();
    assert_ne!(bits(&a),bits(&b));
}
#[test]
fn stateful_or_host_node_never_reuses_even_identical_clock(){
    let g=parse_graph(&json!({"nodes":[
        {"id":"fx","type":"effect","inputs":{"source":"__frame__"},"params":{"effect_kind":"invert"}},
        {"id":"out","type":"exposure","inputs":{"source":"fx"},"params":{"duration":0,"samples":8}}
    ],"output":"out"})).unwrap();
    let p=program::Program::compile(&g,&validate(&g).unwrap()).unwrap();
    assert!(!p.repeatable_at_same_clock());
    let calls=Cell::new(0);
    integrate_exposure(1,1,false,&crate::shutter::weighted_midpoints(0.,0.,8,&crate::shutter::Curve::Box),
        0.,&program::Clock::Local,p.repeatable_at_same_clock(),|_|{calls.set(calls.get()+1);Ok(Frame::new(1,1))}).unwrap();
    assert_eq!(calls.get(),8);
}

#[test]
fn equal_clock_reuse_retains_only_previous_sample_and_skips_zero_weights(){
    let mut calls=Vec::new();
    let samples=[(0.,0.2),(0.,0.),(0.,0.3),(1.,0.4),(0.,0.1)];
    let out=integrate_exposure(1,1,false,&samples,0.,&program::Clock::Local,true,|t|{
        calls.push(t);
        let mut f=Frame::new(1,1);f.d.copy_from_slice(&[t as f32,0.,1.,0.5]);Ok(f)
    }).unwrap();
    assert_eq!(calls,[0.,1.,0.]);assert!((out.d[0]-0.4).abs()<1e-6);
}

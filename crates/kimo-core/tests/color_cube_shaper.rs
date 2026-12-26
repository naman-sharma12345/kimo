//! Native effect regressions: exercise the public apply path, not just parsing.
use kimo_core::{color::lut, effects::{Frame, Params}, keyframe::Prop};
use std::collections::BTreeMap;

fn render(cube: &str, pixels: &[[f32; 4]], intensity: f64) -> Result<Vec<f32>, String> {
    let mut f = Frame { w: pixels.len(), h: 1, d: pixels.iter().flatten().copied().collect() };
    let params = Params::from([("intensity".into(), Prop::new(intensity))]);
    let strings = BTreeMap::from([("cube_text".into(), cube.into())]);
    lut::apply(&params, &strings, &mut f, 0.)?;
    Ok(f.d)
}
const CHANNEL_CURVES: &str = "TITLE \"three curves\"\nLUT_1D_SIZE 3\nDOMAIN_MIN -1 0 0\nDOMAIN_MAX 1 2 1\n0 1 -2\n1 0 1\n2 0 6\n";
const SWAP_RB: &str = "0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n";

#[test]
fn per_channel_domain_linear_interpolation_extended_output_and_alpha() {
    let px = [[-0.5,0.5,0.75,0.3], [-5.,8.,1.5,0.]];
    assert_eq!(render(CHANNEL_CURVES,&px,1.).unwrap(), vec![0.5,0.5,3.5,0.3,0.,0.,6.,0.]);
    assert_eq!(render(CHANNEL_CURVES,&px,0.5).unwrap(), vec![0.,0.5,2.125,0.3,-2.5,4.,3.75,0.]);
}
#[test]
fn combined_shaper_and_lattice_use_independent_ranges_and_red_fastest() {
    // Unrelated input ranges and asymmetric channel responses distinguish
    // using either range twice, reversing stages, or transposing axes.
    let cube = format!("LUT_1D_SIZE 3\nLUT_1D_INPUT_RANGE -2 2\nLUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 10 14\n10 14 10\n13 12 11\n14 10 14\n{SWAP_RB}");
    let src = [[0.,0.,0.,0.6],[-1.,2.,1.,1.],[-3.,-3.,3.,0.]];
    assert_eq!(render(&cube,&src,1.).unwrap(),vec![0.25,0.5,0.75,0.6,0.625,0.,0.375,1.,1.,1.,0.,0.]);
}
#[test]
fn standalone_stage_range_and_combined_default_unit() {
    let pure = format!("LUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE -2 2\n{SWAP_RB}");
    assert_eq!(render(&pure,&[[-1.,0.,1.,1.]],1.).unwrap(),vec![0.75,0.5,0.25,1.]);
    let combo = format!("LUT_1D_SIZE 2\nLUT_3D_SIZE 2\n1 1 1\n0 0 0\n{SWAP_RB}");
    assert_eq!(render(&combo,&[[0.,0.5,1.,0.2]],1.).unwrap(),vec![0.,0.5,1.,0.2]);
}
#[test]
fn file_and_inline_transforms_match_including_comments() {
    let path=std::env::temp_dir().join(format!("kimo-1d-proof-{}.cube",std::process::id()));
    let cube="LUT_1D_SIZE 2  # endpoints\n0 0 0\n1 2 3 # HDR output\n";
    std::fs::write(&path,cube).unwrap();
    let px=[[0.25, 0.375, 1., 0.5]];
    let mut frame=Frame{w:1,h:1,d:px[0].to_vec()};
    lut::apply(&Params::new(),&BTreeMap::from([("path".into(),path.to_str().unwrap().into())]),&mut frame,0.).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(frame.d,render(cube,&px,1.).unwrap());
    assert_eq!(frame.d,vec![0.25,0.75,3.,0.5]);
}
#[test]
fn malformed_or_ambiguous_tables_fail_before_mutation() {
    let hdr=|h:&str| format!("{h}\n0 0 0\n1 1 1\n");
    for cube in [
        hdr("LUT_1D_SIZE 2\nLUT_1D_SIZE 2"), hdr("LUT_1D_SIZE 1"),
        hdr("LUT_1D_SIZE 65537"), hdr("LUT_1D_SIZE 2\nLUT_3D_INPUT_RANGE 0 1"),
        hdr("LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE 2 1"),
        hdr("LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE NaN 1"),
        hdr("LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE 0 1\nLUT_1D_INPUT_RANGE 0 2"),
        hdr("LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE 0 1\nDOMAIN_MAX 1 1 1"),
        hdr("LUT_1D_SIZE 2\nLUT_3D_SIZE 2"), hdr("LUT_1D_SIZE 3"),
        format!("LUT_1D_SIZE 2\nLUT_3D_SIZE 2\nDOMAIN_MAX 1 1 1\n0 0 0\n1 1 1\n{SWAP_RB}"),
        String::from("LUT_1D_SIZE 2\n0 0 0\nLUT_3D_SIZE 2\n1 1 1\n"),
        String::from("LUT_1D_SIZE 2\n0 0 0\n1 1 1\n2 2 2\n"),
        String::from("LUT_1D_SIZE 2\n0 0 0\n1 1 1 extra\n"),
    ] {
        let input=vec![0.5,0.4,0.3,0.2]; let mut frame=Frame{w:1,h:1,d:input.clone()};
        assert!(lut::apply(&Params::new(),&BTreeMap::from([("cube_text".into(),cube.clone())]),&mut frame,0.).is_err(),"accepted {cube}");
        assert_eq!(frame.d,input);
    }
}

#[test]
fn shaped_lattice_matches_ocio_tetrahedral_in_all_six_simplexes() {
    // OpenColorIO 2.5.1, Config.CreateRaw(), FileTransform(INTERP_TETRAHEDRAL).
    // Corner values R*G,G*B,B*R yield a piecewise-linear result distinct from
    // trilinear interpolation in every tested simplex.
    let cube = "LUT_1D_SIZE 3\nLUT_1D_INPUT_RANGE -2 2\nLUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 2 4\n2 2 2\n3 3 3\n4 4 4\n0 0 0\n0 0 0\n0 0 0\n1 0 0\n0 0 0\n0 0 1\n0 1 0\n1 1 1\n";
    let src = [[-1.5,-0.5,1.5,1.],[-1.5,1.5,-0.5,1.],[-0.5,-1.5,1.5,1.],
               [-0.5,1.5,-1.5,1.],[1.5,-1.5,-0.5,1.],[1.5,-0.5,-1.5,1.]];
    let expected = [[0.125,0.375,0.125,1.],[0.125,0.375,0.125,1.],[0.125,0.125,0.375,1.],
                    [0.375,0.125,0.125,1.],[0.125,0.125,0.375,1.],[0.375,0.125,0.125,1.]];
    assert_eq!(render(cube,&src,1.).unwrap(),expected.concat());
}

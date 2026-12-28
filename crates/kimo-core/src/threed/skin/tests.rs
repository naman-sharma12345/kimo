use super::*;
use crate::threed::primitives::Vertex;
fn tr(translation: [f64; 3], rotation: [f64; 4], scale: [f64; 3]) -> Trs {
    Trs {
        translation,
        rotation,
        scale,
    }
}
fn move_only(t: [f64; 3]) -> Trs {
    tr(t, [1., 0., 0., 0.], [1.; 3])
}
fn q_z(deg: f64) -> [f64; 4] {
    let h = deg.to_radians() * 0.5;
    [h.cos(), 0., 0., h.sin()]
}
fn q_x(deg: f64) -> [f64; 4] {
    let h = deg.to_radians() * 0.5;
    [h.cos(), h.sin(), 0., 0.]
}
fn joint(id: &str, parent: Option<&str>, bind: Trs, pose: Option<Trs>) -> Joint {
    Joint {
        id: id.into(),
        parent: parent.map(str::to_owned),
        bind_local: bind,
        pose_local: pose,
        keys: vec![],
    }
}
fn w(j: &str, weight: f64) -> Influence {
    Influence {
        joint: j.into(),
        weight,
    }
}
fn near(a: [f32; 3], b: [f64; 3], tol: f64) {
    for i in 0..3 {
        assert!((f64::from(a[i]) - b[i]).abs() < tol, "{a:?} != {b:?}");
    }
}
fn triangle() -> Stream {
    Stream {
        vertices: [[0., 0., 0.], [2., 0., 0.], [0., 4., 3.]]
            .into_iter()
            .zip([[0., 0.], [1., 0.], [0., 1.]])
            .map(|(position, uv)| Vertex {
                position,
                uv,
                normal: [0., -0.6, 0.8],
                tangent: [1., 0., 0., -1.],
            })
            .collect(),
        indices: vec![[0, 1, 2]],
    }
}
fn rig() -> Skin {
    Skin {
        stream: triangle(),
        joints: vec![
            joint(
                "child",
                Some("root"),
                move_only([1., 0., 0.]),
                Some(tr([1., 0., 0.], [1., 0., 0., 0.], [2., 1., 3.])),
            ),
            joint(
                "root",
                None,
                move_only([10., 0., 0.]),
                Some(move_only([13., 2., 0.])),
            ),
        ],
        weights: vec![vec![w("root", 0.25), w("child", 0.75)]; 3],
        method: Method::LinearBlend,
        morphs: vec![],
    }
}
#[test]
fn bind_pose_bit_exact_and_affine_weighted_normals() {
    let mut sc = rig();
    let out = sc.deform().unwrap();
    // P_child B_child^-1 = (diag(2,1,3),[-8,2,0]);
    // P_root B_root^-1 = (I,[3,2,0]).
    // Blend position slope (1.75,1,2.5) and translation (-5.25,2,0).
    let n = [0., -0.6, 0.8 / 2.5];
    let l = f64::hypot(n[1], n[2]);
    for (v, orig) in out.vertices.iter().zip(&sc.stream.vertices) {
        let [x, y, z] = orig.position.map(f64::from);
        near(v.position, [1.75 * x - 5.25, y + 2., 2.5 * z], 1e-6);
        near(v.normal, n.map(|x| x / l), 1e-6);
        assert_eq!(v.uv, orig.uv);
        assert_eq!(v.tangent, orig.tangent);
    }
    sc.joints.reverse();
    for row in &mut sc.weights {
        row.reverse();
    }
    let reordered = sc.deform().unwrap();
    assert_eq!(
        serde_json::to_vec(&out).unwrap(),
        serde_json::to_vec(&reordered).unwrap()
    );
    sc.joints.iter_mut().for_each(|j| j.pose_local = None);
    assert_eq!(
        serde_json::to_vec(&sc.stream).unwrap(),
        serde_json::to_vec(&sc.deform().unwrap()).unwrap()
    );
}
#[test]
fn hierarchy_and_pose_keys_use_local_pivots() {
    let mut sc = rig();
    sc.joints = vec![
        joint("tip", Some("child"), move_only([2., 0., 0.]), None),
        joint("child", Some("root"), move_only([3., 0., 0.]), None),
        joint("root", None, move_only([1., 0., 0.]), None),
    ];
    sc.weights = vec![vec![w("tip", 1.)]; 3];
    sc.joints[1].keys = vec![
        Key {
            time: 0.,
            local: move_only([3., 0., 0.]),
        },
        Key {
            time: 2.,
            local: tr([3., 0., 0.], q_z(180.), [1.; 3]),
        },
    ];
    let mut mid = sc.clone();
    mid.sample(1.).unwrap();
    let out = mid.deform().unwrap();
    // Child pivot world bind at x=4. Child rotates 90 degrees at halfway;
    // tip inherits the child transform even though tip itself has no keys.
    for (v, base) in out.vertices.iter().zip(&sc.stream.vertices) {
        let [x, y, z] = base.position.map(f64::from);
        near(v.position, [4. - y, x - 4., z], 1e-5);
    }
    assert!(mid.joints.iter().all(|j| j.keys.is_empty()));
    sc.sample(-999.).unwrap();
    assert_eq!(
        serde_json::to_vec(&sc.deform().unwrap()).unwrap(),
        serde_json::to_vec(&sc.stream).unwrap()
    );
}
#[test]
fn dual_quaternion_retains_twist_radius_and_transports_tangent_frame() {
    let mut sc = rig();
    sc.joints = vec![
        joint("root", None, move_only([0.; 3]), None),
        joint(
            "twist",
            Some("root"),
            move_only([0.; 3]),
            Some(tr([0.; 3], q_x(160.), [1.; 3])),
        ),
    ];
    sc.weights = vec![vec![w("root", 0.5), w("twist", 0.5)]; 3];
    let linear = sc.deform().unwrap();
    sc.method = Method::DualQuaternion;
    let dual = sc.deform().unwrap();
    let r = 80_f64.to_radians();
    let rotate = |[x, y, z]: [f64; 3]| [x, y * r.cos() - z * r.sin(), y * r.sin() + z * r.cos()];
    for (v, base) in dual.vertices.iter().zip(&sc.stream.vertices) {
        near(v.position, rotate(base.position.map(f64::from)), 1e-6);
        near(v.normal, rotate(base.normal.map(f64::from)), 1e-6);
    }
    let radius = |v: &Vertex| v.position[1].hypot(v.position[2]);
    assert!((radius(&linear.vertices[2]) - 5. * r.cos() as f32).abs() < 1e-6);
    assert!((radius(&dual.vertices[2]) - 5.).abs() < 1e-6);
    // q and -q describe the same physical rotation.
    sc.joints[1].pose_local.as_mut().unwrap().rotation = q_x(160.).map(|x| -x);
    assert_eq!(
        serde_json::to_vec(&dual).unwrap(),
        serde_json::to_vec(&sc.deform().unwrap()).unwrap()
    );
}
#[test]
fn dual_quaternion_screw_rotation_matches_analytic_midpoint() {
    let mut sc = rig();
    let pivot = [3., 4., 0.];
    let b = move_only(pivot);
    sc.joints = vec![
        joint("base", None, move_only([0.; 3]), None),
        joint("turn", Some("base"), b, Some(tr(pivot, q_z(90.), [1.; 3]))),
    ];
    sc.method = Method::DualQuaternion;
    sc.weights = vec![vec![w("base", 0.5), w("turn", 0.5)]; 3];
    let d = sc.deform().unwrap();
    let c = 0.5f64.sqrt();
    for (v, orig) in d.vertices.iter().zip(&sc.stream.vertices) {
        let [x, y, z] = orig.position.map(f64::from);
        near(
            v.position,
            [
                pivot[0] + c * (x - pivot[0]) - c * (y - pivot[1]),
                pivot[1] + c * (x - pivot[0]) + c * (y - pivot[1]),
                z,
            ],
            1e-6,
        );
    }
}
#[test]
fn rejects_bad_hierarchy_influences_keys_and_singular_deformation() {
    let sc = rig();
    for modification in 0..9 {
        let mut s = sc.clone();
        match modification {
            0 => s.joints[1].parent = Some("child".into()),
            1 => s.joints[0].parent = Some("missing".into()),
            2 => s.weights[0][0].joint = "ghost".into(),
            3 => s.weights[0][1].joint = "root".into(),
            4 => s.weights[0][0].weight = 0.19,
            5 => s.joints[0].pose_local.as_mut().unwrap().scale[0] = 0.,
            6 => s.joints[0].pose_local.as_mut().unwrap().rotation = [0.; 4],
            7 => s.method = Method::DualQuaternion, // affine scale/shear unsupported
            _ => s.weights.pop().map(|_| ()).unwrap(),
        };
        assert!(
            s.deform().is_err(),
            "malformed fixture {modification} accepted"
        );
    }
    let mut singular = sc;
    singular.joints = vec![
        joint("root", None, move_only([0.; 3]), None),
        joint(
            "child",
            Some("root"),
            move_only([0.; 3]),
            Some(tr([0.; 3], [0., 1., 0., 0.], [1.; 3])),
        ),
    ];
    singular.weights = vec![vec![w("root", 0.5), w("child", 0.5)]; 3];
    assert!(singular.deform().unwrap_err().contains("singular"));
}

#[test]
fn failed_nonrigid_pose_sample_keeps_original_editable_rig() {
    let mut sc = rig();
    sc.method = Method::DualQuaternion;
    sc.joints[0].pose_local = None;
    sc.joints[0].keys = vec![
        Key {
            time: 0.,
            local: sc.joints[0].bind_local,
        },
        Key {
            time: 1.,
            local: tr([1., 0., 0.], [1., 0., 0., 0.], [2., 1., 1.]),
        },
    ];
    let before = serde_json::to_vec(&sc).unwrap();
    assert!(sc.sample(1.).unwrap_err().contains("requires rigid"));
    assert_eq!(before, serde_json::to_vec(&sc).unwrap());
}
#[test]
fn opposing_quaternion_hemispheres_do_not_collapse_a_near_half_turn() {
    // Average 179 and -179 degrees. They are only two degrees apart:
    // a naive average of the real quaternion components may incorrectly
    // snap near identity rather than a half-turn.
    let mut sc = rig();
    sc.joints = vec![
        joint(
            "A",
            None,
            move_only([0.; 3]),
            Some(tr([0.; 3], q_z(179.), [1.; 3])),
        ),
        joint(
            "B",
            None,
            move_only([0.; 3]),
            Some(tr([0.; 3], q_z(-179.), [1.; 3])),
        ),
    ];
    sc.method = Method::DualQuaternion;
    sc.weights = vec![vec![w("A", 0.5), w("B", 0.5)]; 3];
    let out = sc.deform().unwrap();
    near(out.vertices[1].position, [-2., 0., 0.], 1e-6);
    sc.joints.reverse();
    for w in &mut sc.weights {
        w.reverse();
    }
    assert_eq!(
        serde_json::to_vec(&out).unwrap(),
        serde_json::to_vec(&sc.deform().unwrap()).unwrap()
    );
}

#[test]
fn sparse_additive_morphs_apply_before_skin_normalize_frames_and_reorder_exactly() {
    let mut sc = rig();
    sc.joints = vec![joint(
        "root",
        None,
        move_only([0.; 3]),
        Some(tr([0.; 3], q_z(90.), [1.; 3])),
    )];
    sc.weights = vec![vec![w("root", 1.)]; 3];
    sc.morphs = vec![
        MorphTarget {
            id: "ZSmile".into(),
            weight: 0.,
            keys: vec![
                MorphKey {
                    time: 0.,
                    weight: 0.,
                },
                MorphKey {
                    time: 2.,
                    weight: 1.,
                },
            ],
            deltas: vec![MorphDelta {
                vertex: 1,
                position: [0., 2., 0.],
                normal: [0., 0.6, 0.2],
                tangent: [0., 0., 0.4],
            }],
        },
        MorphTarget {
            id: "ACorrective".into(),
            weight: 0.25,
            keys: vec![],
            deltas: vec![MorphDelta {
                vertex: 1,
                position: [1., 0., 0.],
                normal: [0.; 3],
                tangent: [0.; 3],
            }],
        },
    ];
    let mut posed = sc.clone();
    posed.sample(1.).unwrap();
    assert_eq!(posed.morphs[0].weight, 0.5);
    assert!(posed.morphs[0].keys.is_empty() && !sc.morphs[0].keys.is_empty());
    let out = posed.deform().unwrap();
    // Base [2,0,0] + [0,1,0] + [0.25,0,0], then rotate +90 Z.
    near(out.vertices[1].position, [-1., 2.25, 0.], 1e-6);
    let norm = (0.3_f64 * 0.3 + 0.9 * 0.9).sqrt();
    near(out.vertices[1].normal, [0.3 / norm, 0., 0.9 / norm], 1e-6);
    assert_eq!(out.vertices[1].tangent[3], -1.);
    assert_eq!(out.indices, sc.stream.indices);
    assert_eq!(out.vertices[1].uv, sc.stream.vertices[1].uv);
    posed.morphs.reverse();
    assert_eq!(
        serde_json::to_vec(&out).unwrap(),
        serde_json::to_vec(&posed.deform().unwrap()).unwrap()
    );
    // Zero-weight no-op also preserves the exact bind stream, not a rounded morph.
    posed.joints[0].pose_local = None;
    posed.morphs.iter_mut().for_each(|m| m.weight = 0.);
    assert_eq!(
        serde_json::to_vec(&sc.stream).unwrap(),
        serde_json::to_vec(&posed.deform().unwrap()).unwrap()
    );
}

#[test]
fn invalid_morph_topology_weights_keys_and_degenerate_pose_rejected() {
    let mut sc = rig();
    sc.joints.iter_mut().for_each(|j| j.pose_local = None);
    let shape = MorphTarget {
        id: "Shape".into(),
        weight: 1.,
        keys: vec![],
        deltas: vec![MorphDelta {
            vertex: 1,
            position: [0., 1., 0.],
            normal: [0.; 3],
            tangent: [0.; 3],
        }],
    };
    sc.morphs = vec![shape.clone()];
    sc.morphs[0].weight = 1.1;
    assert!(sc.validate().unwrap_err().contains("0..1"));
    sc.morphs[0] = shape.clone();
    sc.morphs[0].deltas.push(shape.deltas[0].clone());
    assert!(sc.validate().unwrap_err().contains("indices"));
    sc.morphs[0] = shape.clone();
    sc.morphs[0].keys = vec![
        MorphKey {
            time: 1.,
            weight: 0.,
        },
        MorphKey {
            time: 1.,
            weight: 1.,
        },
    ];
    assert!(sc.validate().unwrap_err().contains("increasing"));
    sc.morphs[0] = shape.clone();
    sc.morphs[0].deltas[0].position = [-2., 0., 0.];
    assert!(sc.deform().unwrap_err().contains("zero-area"));
    sc.morphs[0] = shape;
    sc.morphs[0].deltas[0].normal = sc.stream.vertices[1].normal.map(|v| -f64::from(v));
    assert!(sc
        .deform()
        .unwrap_err()
        .contains("degenerate blendshape frame"));
}

#[test]
fn analytic_ik_preserves_local_bind_offsets_and_solves_under_rotated_parent() {
    let mut sc = rig();
    sc.joints = vec![
        joint("tip", Some("middle"), move_only([0., 0., 3.]), None),
        joint(
            "carrier",
            None,
            move_only([3., -1., 2.]),
            Some(tr([3., -1., 2.], q_z(90.), [1.; 3])),
        ),
        joint(
            "middle",
            Some("root"),
            move_only([0., 2., 0.]),
            Some(tr([0., 2., 0.], q_x(31.), [1.; 3])),
        ),
        joint(
            "root",
            Some("carrier"),
            move_only([1., 0., 0.]),
            Some(tr([1., 0., 0.], q_x(23.), [1.; 3])),
        ),
    ];
    sc.weights = vec![vec![w("middle", 1.)]; 3];
    sc.method = Method::DualQuaternion;
    let req = IkRequest {
        root: "root".into(),
        middle: "middle".into(),
        tip: "tip".into(),
        target: [6., 0., 2.],
        pole: [3., 4., 2.],
        bend_limits_degrees: [0., 180.],
        unreachable: Reach::Reject,
        preserve_tip_world_orientation: true,
    };
    let old = sc.clone();
    let solved = sc.solve_two_bone_ik(&req).unwrap();
    let n = |a: [f64; 3], b: [f64; 3]| {
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9),
            "{a:?} != {b:?}"
        )
    };
    n(solved.root_position, [3., 0., 2.]);
    n(
        solved.middle_position,
        [3. + 2. / 3., 32_f64.sqrt() / 3., 2.],
    );
    n(solved.tip_position, req.target);
    assert!(solved.target_error < 1e-9);
    assert_eq!(solved.bone_lengths, [2., 3.]);
    assert!(solved.tip_world_orientation_preserved);
    let matrices = |skin: &Skin| {
        let ids = skin.ids().unwrap();
        let nodes: Vec<_> = skin
            .joints
            .iter()
            .map(|j| Node {
                parent: j.parent.as_deref().map(|p| ids[p]),
                local: j.pose_local.unwrap_or(j.bind_local).matrix().unwrap(),
                mesh: None,
            })
            .collect();
        world_matrices(&nodes, 0).unwrap()
    };
    let (a, b) = (matrices(&old), matrices(&sc)); // same tip world orientation (tip array index 0)
    for i in 0..3 {
        for j in 0..3 {
            assert!((a[0][i][j] - b[0][i][j]).abs() < 1e-9);
        }
    }
    for (x, y) in old.joints.iter().zip(&sc.joints) {
        assert_eq!(
            serde_json::to_vec(&x.bind_local).unwrap(),
            serde_json::to_vec(&y.bind_local).unwrap()
        );
        assert_eq!(
            x.pose_local.unwrap_or(x.bind_local).translation,
            y.pose_local.unwrap_or(y.bind_local).translation
        );
    }
    assert_eq!(
        serde_json::to_vec(&old.joints[1]).unwrap(),
        serde_json::to_vec(&sc.joints[1]).unwrap()
    );
    assert_eq!(
        serde_json::to_vec(&old.stream).unwrap(),
        serde_json::to_vec(&sc.stream).unwrap()
    );
    assert_eq!(
        serde_json::to_vec(&old.weights).unwrap(),
        serde_json::to_vec(&sc.weights).unwrap()
    );
    sc.deform().unwrap();
    let before = serde_json::to_vec(&sc).unwrap();
    let mut bad = req.clone();
    bad.target = [9., 0., 2.];
    assert!(sc
        .solve_two_bone_ik(&bad)
        .unwrap_err()
        .contains("unreachable"));
    assert_eq!(serde_json::to_vec(&sc).unwrap(), before);
    bad.unreachable = Reach::Clamp;
    bad.preserve_tip_world_orientation = false;
    let solved = sc.solve_two_bone_ik(&bad).unwrap();
    n(solved.tip_position, [8., 0., 2.]);
    assert!(solved.clamped);
    assert!(solved.bend_degrees < 1e-6);
}

#[test]
fn ik_actual_fk_handles_near_axial_poles_and_exact_tiny_or_folded_locks() {
    let mut sc = rig();
    sc.joints = vec![
        joint("root", None, move_only([0.; 3]), None),
        joint("middle", Some("root"), move_only([2., 0., 0.]), None),
        joint("tip", Some("middle"), move_only([2.1, 0., 0.]), None),
    ];
    sc.weights = vec![vec![w("root", 1.)]; 3];
    sc.method = Method::DualQuaternion;
    let target = [1.2323412, 2.7467291, -0.8376183];
    let n = |v: [f64; 3]| v[0].hypot(v[1]).hypot(v[2]);
    let direction = target.map(|v| v / n(target));
    let side = [direction[1], -direction[0], 0.];
    let side = side.map(|v| v / n(side));
    let pole = std::array::from_fn(|i| 5. * direction[i] + 5e-9 * side[i]);
    let mut req = IkRequest {
        root: "root".into(),
        middle: "middle".into(),
        tip: "tip".into(),
        target,
        pole,
        bend_limits_degrees: [0., 180.],
        unreachable: Reach::Reject,
        preserve_tip_world_orientation: true,
    };
    let near = sc.clone().solve_two_bone_ik(&req).unwrap();
    assert!(near.target_error < 1e-12);
    req.target = [4.1, 0., 0.];
    req.pole = [0., 1., 0.];
    req.unreachable = Reach::Clamp;
    for angle in [1e-8, 1e-6, 179.999999, 180.] {
        req.bend_limits_degrees = [angle, angle];
        let mut trial = sc.clone();
        let actual = trial.solve_two_bone_ik(&req).unwrap();
        assert!(
            (actual.bend_degrees - angle).abs() < 1e-9,
            "{angle}: {}",
            actual.bend_degrees
        );
        assert!(trial.deform().is_ok());
        if angle == 180. {
            assert!(actual.middle_position[1].abs() < 1e-12);
        } else {
            assert!(actual.middle_position[1] > 0.);
        }
    }
}

#[test]
fn immutable_pose_matches_sample_then_deform_for_lbs_dq_and_keyed_morphs() {
    for method in [Method::LinearBlend, Method::DualQuaternion] {
        let mut s = rig();
        s.method = method;
        s.joints[0].pose_local = None;
        s.joints[1].pose_local = None;
        s.joints[0].keys = vec![
            Key {
                time: 0.,
                local: move_only([1., 0., 0.]),
            },
            Key {
                time: 2.,
                local: tr([1., 0., 0.], q_z(155.), [1.; 3]),
            },
        ];
        s.joints[1].keys = vec![
            Key {
                time: 0.,
                local: move_only([10., 0., 0.]),
            },
            Key {
                time: 2.,
                local: move_only([11., 0.5, 0.]),
            },
        ];
        s.morphs = vec![MorphTarget {
            id: "raise".into(),
            weight: 0.,
            keys: vec![
                MorphKey {
                    time: 0.,
                    weight: 0.,
                },
                MorphKey {
                    time: 2.,
                    weight: 1.,
                },
            ],
            deltas: vec![MorphDelta {
                vertex: 2,
                position: [0.1, 0.2, 0.3],
                normal: [0., 0., 0.],
                tangent: [0., 0., 0.],
            }],
        }];
        let original = serde_json::to_vec(&s).unwrap();
        for t in [-1., 0., 0.125, 0.5, 1., 1.732, 2., 3.] {
            let mut copy = s.clone();
            copy.sample(t).unwrap();
            let pose = s.deform_at(t).unwrap();
            let legacy = copy.deform().unwrap();
            assert_eq!(
                serde_json::to_vec(&pose).unwrap(),
                serde_json::to_vec(&legacy).unwrap()
            );
            assert_eq!(serde_json::to_vec(&s).unwrap(), original);
        }
    }
}

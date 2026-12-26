//! Editable analytic two-bone IK on a rigid native skin pose. No persistent
//! constraint graph: solve a concrete source-local pose, then bake or export.
use super::ik_math::*;
use super::{math::DualQuat, valid_id, Method, Skin, Trs};
use crate::threed::mesh::{world_matrices, Matrix, Node};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    #[default]
    Reject,
    Clamp,
}
fn default_bends() -> [f64; 2] {
    [0., 180.]
}
fn default_preserve() -> bool {
    true
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IkRequest {
    pub root: String,
    pub middle: String,
    pub tip: String,
    pub target: [f64; 3],
    pub pole: [f64; 3],
    #[serde(default = "default_bends")]
    pub bend_limits_degrees: [f64; 2],
    #[serde(default)]
    pub unreachable: Reach,
    #[serde(default = "default_preserve")]
    pub preserve_tip_world_orientation: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct IkSolution {
    pub root_position: V3,
    pub middle_position: V3,
    pub tip_position: V3,
    pub bone_lengths: [f64; 2],
    pub requested_distance: f64,
    pub solved_distance: f64,
    pub target_error: f64,
    pub bend_degrees: f64,
    pub clamped: bool,
    pub tip_world_orientation_preserved: bool,
}
fn current(skin: &Skin, poses: &[Option<Trs>], i: usize) -> Trs {
    poses[i].unwrap_or(skin.joints[i].bind_local)
}
fn worlds(
    skin: &Skin,
    poses: &[Option<Trs>],
    ids: &HashMap<&str, usize>,
) -> Result<Vec<Matrix>, String> {
    let mut nodes = Vec::with_capacity(skin.joints.len());
    for (i, j) in skin.joints.iter().enumerate() {
        nodes.push(Node {
            parent: j.parent.as_deref().map(|p| ids[p]),
            local: current(skin, poses, i).matrix()?,
            mesh: None,
        });
    }
    world_matrices(&nodes, 0)
}
fn world_q(
    skin: &Skin,
    poses: &[Option<Trs>],
    ids: &HashMap<&str, usize>,
    mut i: usize,
) -> Result<Q, String> {
    let mut chain = Vec::new();
    loop {
        chain.push(i);
        match skin.joints[i].parent.as_deref() {
            Some(p) => i = ids[p],
            None => break,
        }
    }
    let mut q = ID_Q;
    for i in chain.into_iter().rev() {
        q = qunit(qmul(q, qunit(current(skin, poses, i).rotation)?))?;
    }
    Ok(q)
}
fn origin(m: &Matrix) -> V3 {
    [m[0][3], m[1][3], m[2][3]]
}
fn with_rotation(mut t: Trs, rotation: Q) -> Trs {
    t.rotation = rotation;
    t
}
impl Skin {
    /// Input points are in source mesh coordinates, before any placed node
    /// transform. All references to a shared source therefore receive one pose.
    pub fn solve_two_bone_ik(&mut self, req: &IkRequest) -> Result<IkSolution, String> {
        self.validate()?;
        if ![&req.root, &req.middle, &req.tip]
            .iter()
            .all(|id| valid_id(id))
            || req.root == req.middle
            || req.root == req.tip
            || req.middle == req.tip
        {
            return Err("IK requires three distinct valid joint identifiers".into());
        }
        if req
            .target
            .iter()
            .chain(&req.pole)
            .any(|v| !v.is_finite() || v.abs() > 1e9)
        {
            return Err(
                "IK requires finite source-local target and pole coordinates abs<=1e9".into(),
            );
        }
        if self.joints.iter().any(|j| !j.keys.is_empty())
            || self.morphs.iter().any(|m| !m.keys.is_empty())
        {
            return Err(
                "IK requires a static pose; explicitly sample the source's keys first".into(),
            );
        }
        if self.joints.iter().any(|j| {
            j.bind_local.scale != [1.; 3] || j.pose_local.is_some_and(|t| t.scale != [1.; 3])
        }) {
            return Err(
                "IK requires a rigid unit-scale bind and pose rig; no scale/shear solving".into(),
            );
        }
        let ids = self.ids()?;
        let index = |n: &str| {
            ids.get(n)
                .copied()
                .ok_or_else(|| format!("IK joint {n} missing"))
        };
        let (r, m, t) = (index(&req.root)?, index(&req.middle)?, index(&req.tip)?);
        if self.joints[m].parent.as_deref() != Some(req.root.as_str())
            || self.joints[t].parent.as_deref() != Some(req.middle.as_str())
        {
            return Err("IK requires direct root -> middle -> tip parent chain".into());
        }
        let mut poses: Vec<_> = self.joints.iter().map(|j| j.pose_local).collect();
        let old = worlds(self, &poses, &ids)?;
        let p = origin(&old[r]);
        let (a, b) = (
            current(self, &poses, m).translation,
            current(self, &poses, t).translation,
        );
        let lengths = [len(a), len(b)];
        let g = geometry(
            p,
            req.target,
            req.pole,
            lengths[0],
            lengths[1],
            req.bend_limits_degrees,
            matches!(req.unreachable, Reach::Clamp),
        )?;
        let root_parent = self.joints[r]
            .parent
            .as_deref()
            .map(|q| world_q(self, &poses, &ids, ids[q]))
            .transpose()?
            .unwrap_or(ID_Q);
        let (old_r, old_m, old_t) = (
            world_q(self, &poses, &ids, r)?,
            world_q(self, &poses, &ids, m)?,
            world_q(self, &poses, &ids, t)?,
        );
        // Minimal swing at root, then inherit that rotation in the middle
        // joint before the second minimal swing. This avoids resetting twist.
        let d0 = swing(rotate(old_r, a), sub(g.middle, p), g.plane_normal)?;
        let new_r = qunit(qmul(d0, old_r))?;
        let inherited_m = qunit(qmul(d0, old_m))?;
        let d1 = swing(rotate(inherited_m, b), sub(g.tip, g.middle), g.plane_normal)?;
        let new_m = qunit(qmul(d1, inherited_m))?;
        poses[r] = Some(with_rotation(
            current(self, &poses, r),
            qunit(qmul(conj(root_parent), new_r))?,
        ));
        poses[m] = Some(with_rotation(
            current(self, &poses, m),
            qunit(qmul(conj(new_r), new_m))?,
        ));
        if req.preserve_tip_world_orientation {
            poses[t] = Some(with_rotation(
                current(self, &poses, t),
                qunit(qmul(conj(new_m), old_t))?,
            ));
        }
        // Prove candidate palettes using the actual skin kernel (no mutation
        // before all checks), and confirm native forward kinematics agrees
        // with the geometric solution, including ancestor transforms.
        let palettes = self.palettes(&ids, Some(&poses))?;
        if matches!(self.method, Method::DualQuaternion) {
            for p in &palettes {
                DualQuat::from_rigid(p)?;
            }
        }
        let solved = worlds(self, &poses, &ids)?;
        let (pr, pm, pt) = (origin(&solved[r]), origin(&solved[m]), origin(&solved[t]));
        let short = lengths[0].min(lengths[1]);
        let coordinate_scale = pr
            .iter()
            .chain(&pm)
            .chain(&pt)
            .fold(lengths[0] + lengths[1], |a, x| a.max(x.abs()));
        // Verify the short as well as the long bone. Allow binary64 chain
        // accumulation (up to 256 joints), not a tolerance based solely on
        // the largest segment that could conceal a tiny segment's loss.
        let coordinate_error = coordinate_scale * 512. * f64::EPSILON;
        let tol = short * 1e-8 + coordinate_error;
        if len(sub(pr, p)) > tol || len(sub(pm, g.middle)) > tol || len(sub(pt, g.tip)) > tol {
            return Err("IK native forward-kinematic residual exceeded tolerance".into());
        }
        let (a, b) = (sub(pm, pr), sub(pt, pm));
        let (la, lb) = (len(a), len(b));
        if (la - lengths[0]).abs() > lengths[0] * 1e-8 + coordinate_error
            || (lb - lengths[1]).abs() > lengths[1] * 1e-8 + coordinate_error
            || la == 0.
            || lb == 0.
        {
            return Err("IK native forward kinematics lost a bone length".into());
        }
        let (ua, ub) = (mul(a, 1. / la), mul(b, 1. / lb));
        let native_bend = len(cross(ua, ub)).atan2(dot(ua, ub)).to_degrees();
        let native_distance = len(sub(pt, pr));
        let angle_tol = 1e-7 + (tol / short).to_degrees();
        if (native_bend - g.bend_degrees).abs() > angle_tol
            || (native_distance - g.solved_distance).abs() > tol
        {
            return Err(
                "IK native forward kinematics disagrees with solved bend or distance".into(),
            );
        }
        if req.preserve_tip_world_orientation {
            let after = world_q(self, &poses, &ids, t)?;
            let d: f64 = after.iter().zip(old_t).map(|(a, b)| a * b).sum();
            if d.abs() < 1. - 1e-10 {
                return Err("IK failed to preserve tip world orientation".into());
            }
        }
        // Borrowed ID table no longer used, safely commit precisely the pose
        // members of this chain. Bind pose, topology, keys, weights are untouched.
        self.joints[r].pose_local = poses[r];
        self.joints[m].pose_local = poses[m];
        if req.preserve_tip_world_orientation {
            self.joints[t].pose_local = poses[t];
        }
        Ok(IkSolution {
            root_position: pr,
            middle_position: pm,
            tip_position: pt,
            bone_lengths: lengths,
            requested_distance: g.requested_distance,
            solved_distance: native_distance,
            target_error: len(sub(pt, req.target)),
            bend_degrees: native_bend,
            clamped: g.clamped,
            tip_world_orientation_preserved: req.preserve_tip_world_orientation,
        })
    }
}

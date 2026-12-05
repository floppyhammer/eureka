use glam::{Mat4, Quat, Vec3};
use std::collections::HashMap;

/// Interpolation mode matching glTF 2.0 animation sampler interpolation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkeletalInterpolation {
    Linear,
    Step,
    CubicSpline,
}

/// Keyframe track for a single node property (translation, rotation, or scale).
#[derive(Debug, Clone)]
pub struct KeyframeTrack<T> {
    pub times: Vec<f32>,
    /// For `Linear` and `Step`: 1 value per keyframe.
    /// For `CubicSpline`: 3 values per keyframe `[in_tangent, value, out_tangent]`.
    pub values: Vec<T>,
    pub interpolation: SkeletalInterpolation,
}

impl<T: Copy> KeyframeTrack<T> {
    pub fn duration(&self) -> f32 {
        self.times.last().copied().unwrap_or(0.0)
    }

    fn find_segment(&self, time: f32) -> (usize, usize, f32) {
        let n = self.times.len();
        if n <= 1 || time <= self.times[0] {
            return (0, 0, 0.0);
        }
        if time >= self.times[n - 1] {
            return (n - 1, n - 1, 0.0);
        }
        let next = self.times.partition_point(|&t| t <= time).min(n - 1);
        let prev = next.saturating_sub(1);
        let dt = self.times[next] - self.times[prev];
        let alpha = if dt > 1e-6 {
            ((time - self.times[prev]) / dt).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (prev, next, alpha)
    }
}

impl KeyframeTrack<Vec3> {
    pub fn sample(&self, time: f32) -> Option<Vec3> {
        if self.times.is_empty() || self.values.is_empty() {
            return None;
        }
        let (i0, i1, t) = self.find_segment(time);
        match self.interpolation {
            SkeletalInterpolation::Step => Some(self.values[i0]),
            SkeletalInterpolation::Linear => Some(self.values[i0].lerp(self.values[i1], t)),
            SkeletalInterpolation::CubicSpline => {
                if i0 == i1 {
                    return Some(self.values[i0 * 3 + 1]);
                }
                let dt = self.times[i1] - self.times[i0];
                let p0 = self.values[i0 * 3 + 1];
                let b0 = self.values[i0 * 3 + 2] * dt;
                let p1 = self.values[i1 * 3 + 1];
                let a1 = self.values[i1 * 3] * dt;

                let t2 = t * t;
                let t3 = t2 * t;
                let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
                let h10 = t3 - 2.0 * t2 + t;
                let h01 = -2.0 * t3 + 3.0 * t2;
                let h11 = t3 - t2;
                Some(p0 * h00 + b0 * h10 + p1 * h01 + a1 * h11)
            }
        }
    }
}

impl KeyframeTrack<Quat> {
    pub fn sample(&self, time: f32) -> Option<Quat> {
        if self.times.is_empty() || self.values.is_empty() {
            return None;
        }
        let (i0, i1, t) = self.find_segment(time);
        match self.interpolation {
            SkeletalInterpolation::Step => Some(self.values[i0].normalize()),
            SkeletalInterpolation::Linear => Some(self.values[i0].slerp(self.values[i1], t)),
            SkeletalInterpolation::CubicSpline => {
                if i0 == i1 {
                    return Some(self.values[i0 * 3 + 1].normalize());
                }
                let dt = self.times[i1] - self.times[i0];
                let p0 = self.values[i0 * 3 + 1];
                let b0 = self.values[i0 * 3 + 2] * dt;
                let p1 = self.values[i1 * 3 + 1];
                let a1 = self.values[i1 * 3] * dt;

                let t2 = t * t;
                let t3 = t2 * t;
                let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
                let h10 = t3 - 2.0 * t2 + t;
                let h01 = -2.0 * t3 + 3.0 * t2;
                let h11 = t3 - t2;
                Some((p0 * h00 + b0 * h10 + p1 * h01 + a1 * h11).normalize())
            }
        }
    }
}

/// Animation curves targeting a single glTF node.
#[derive(Debug, Clone)]
pub struct NodeAnimationChannel {
    pub gltf_node_index: usize,
    pub translation: Option<KeyframeTrack<Vec3>>,
    pub rotation: Option<KeyframeTrack<Quat>>,
    pub scale: Option<KeyframeTrack<Vec3>>,
}

/// A skeletal animation clip parsed from glTF.
#[derive(Debug, Clone)]
pub struct SkeletalAnimationClip {
    pub name: String,
    pub duration: f32,
    pub channels: Vec<NodeAnimationChannel>,
}

impl SkeletalAnimationClip {
    pub fn from_gltf(animation: &gltf::Animation, buffers: &[gltf::buffer::Data]) -> Self {
        let name = animation
            .name()
            .unwrap_or("UnnamedAnimation")
            .to_string();

        let mut channel_map: HashMap<usize, NodeAnimationChannel> = HashMap::new();
        let mut duration = 0.0f32;

        for channel in animation.channels() {
            let target = channel.target();
            let node_idx = target.node().index();
            let sampler = channel.sampler();
            let interpolation = match sampler.interpolation() {
                gltf::animation::Interpolation::Linear => SkeletalInterpolation::Linear,
                gltf::animation::Interpolation::Step => SkeletalInterpolation::Step,
                gltf::animation::Interpolation::CubicSpline => SkeletalInterpolation::CubicSpline,
            };

            let reader = channel.reader(|buffer| Some(&buffers[buffer.index()]));
            let Some(inputs) = reader.read_inputs() else {
                continue;
            };
            let times: Vec<f32> = inputs.collect();
            if let Some(&last_t) = times.last() {
                duration = duration.max(last_t);
            }

            let entry = channel_map
                .entry(node_idx)
                .or_insert_with(|| NodeAnimationChannel {
                    gltf_node_index: node_idx,
                    translation: None,
                    rotation: None,
                    scale: None,
                });

            if let Some(outputs) = reader.read_outputs() {
                match outputs {
                    gltf::animation::util::ReadOutputs::Translations(iter) => {
                        let values: Vec<Vec3> = iter.map(Vec3::from_array).collect();
                        entry.translation = Some(KeyframeTrack {
                            times,
                            values,
                            interpolation,
                        });
                    }
                    gltf::animation::util::ReadOutputs::Rotations(iter) => {
                        let values: Vec<Quat> = iter
                            .into_f32()
                            .map(|q| Quat::from_array(q).normalize())
                            .collect();
                        entry.rotation = Some(KeyframeTrack {
                            times,
                            values,
                            interpolation,
                        });
                    }
                    gltf::animation::util::ReadOutputs::Scales(iter) => {
                        let values: Vec<Vec3> = iter.map(Vec3::from_array).collect();
                        entry.scale = Some(KeyframeTrack {
                            times,
                            values,
                            interpolation,
                        });
                    }
                    gltf::animation::util::ReadOutputs::MorphTargetWeights(_) => {}
                }
            }
        }

        Self {
            name,
            duration,
            channels: channel_map.into_values().collect(),
        }
    }
}

/// A single node in the glTF scene hierarchy used for skeletal evaluation.
#[derive(Debug, Clone)]
pub struct SkeletonNode {
    pub name: String,
    pub gltf_node_index: usize,
    pub parent: Option<usize>,
    pub default_translation: Vec3,
    pub default_rotation: Quat,
    pub default_scale: Vec3,
}

/// A glTF skin binding joints to inverse bind matrices.
#[derive(Debug, Clone)]
pub struct SkinData {
    /// Indices into `Skeleton::nodes`.
    pub joints: Vec<usize>,
    pub inverse_bind_matrices: Vec<Mat4>,
    /// Index into `Skeleton::nodes` of the mesh node that owns this skin (if known).
    pub mesh_node: Option<usize>,
}

/// Runtime skeleton hierarchy and evaluated skinning matrices for a `Model`.
#[derive(Debug, Clone)]
pub struct Skeleton {
    pub nodes: Vec<SkeletonNode>,
    pub skins: Vec<SkinData>,
    /// Maps glTF node index -> index in `self.nodes`.
    pub gltf_to_node: HashMap<usize, usize>,
    /// Evaluated joint matrices per skin: `skin_matrices[skin_idx][joint_idx]`.
    pub skin_matrices: Vec<Vec<Mat4>>,
    /// Previous rendered frame's joint matrices per skin (for velocity buffer).
    pub prev_skin_matrices: Vec<Vec<Mat4>>,
}

impl Skeleton {
    pub fn new(
        nodes: Vec<SkeletonNode>,
        skins: Vec<SkinData>,
        gltf_to_node: HashMap<usize, usize>,
    ) -> Self {
        let skin_matrices = skins
            .iter()
            .map(|s| vec![Mat4::IDENTITY; s.joints.len()])
            .collect();
        let mut skeleton = Self {
            nodes,
            skins,
            gltf_to_node,
            skin_matrices,
            prev_skin_matrices: Vec::new(),
        };
        skeleton.evaluate(None, 0.0);
        skeleton
    }

    /// Evaluate all node transforms at `time` (using `clip` if provided) and update `skin_matrices`.
    pub fn evaluate(&mut self, clip: Option<&SkeletalAnimationClip>, time: f32) {
        let node_count = self.nodes.len();
        if node_count == 0 {
            return;
        }

        let mut translations: Vec<Vec3> = self
            .nodes
            .iter()
            .map(|n| n.default_translation)
            .collect();
        let mut rotations: Vec<Quat> = self.nodes.iter().map(|n| n.default_rotation).collect();
        let mut scales: Vec<Vec3> = self.nodes.iter().map(|n| n.default_scale).collect();

        if let Some(clip) = clip {
            let eval_time = if clip.duration > 1e-6 {
                time % clip.duration
            } else {
                0.0
            };
            for ch in &clip.channels {
                if let Some(&idx) = self.gltf_to_node.get(&ch.gltf_node_index) {
                    if let Some(ref track) = ch.translation {
                        if let Some(v) = track.sample(eval_time) {
                            translations[idx] = v;
                        }
                    }
                    if let Some(ref track) = ch.rotation {
                        if let Some(q) = track.sample(eval_time) {
                            rotations[idx] = q;
                        }
                    }
                    if let Some(ref track) = ch.scale {
                        if let Some(s) = track.sample(eval_time) {
                            scales[idx] = s;
                        }
                    }
                }
            }
        }

        let local_mats: Vec<Mat4> = (0..node_count)
            .map(|i| Mat4::from_scale_rotation_translation(scales[i], rotations[i], translations[i]))
            .collect();

        let mut global_mats = vec![Mat4::IDENTITY; node_count];
        let mut computed = vec![false; node_count];

        fn resolve_global(
            idx: usize,
            nodes: &[SkeletonNode],
            local_mats: &[Mat4],
            global_mats: &mut [Mat4],
            computed: &mut [bool],
        ) -> Mat4 {
            if computed[idx] {
                return global_mats[idx];
            }
            let mat = if let Some(parent) = nodes[idx].parent {
                resolve_global(parent, nodes, local_mats, global_mats, computed) * local_mats[idx]
            } else {
                local_mats[idx]
            };
            global_mats[idx] = mat;
            computed[idx] = true;
            mat
        }

        for i in 0..node_count {
            resolve_global(i, &self.nodes, &local_mats, &mut global_mats, &mut computed);
        }

        for (skin_idx, skin) in self.skins.iter().enumerate() {
            let mesh_inv = skin
                .mesh_node
                .map(|m_idx| global_mats[m_idx].inverse())
                .unwrap_or(Mat4::IDENTITY);

            for (j, &joint_node_idx) in skin.joints.iter().enumerate() {
                let ibm = skin
                    .inverse_bind_matrices
                    .get(j)
                    .copied()
                    .unwrap_or(Mat4::IDENTITY);
                self.skin_matrices[skin_idx][j] = mesh_inv * global_mats[joint_node_idx] * ibm;
            }
        }
    }
}

/// Playback state for skeletal animations attached to a `Model`.
#[derive(Debug, Clone)]
pub struct SkeletalAnimationState {
    pub active_clip: Option<usize>,
    pub time: f32,
    pub speed: f32,
    pub looping: bool,
    pub playing: bool,
}

impl Default for SkeletalAnimationState {
    fn default() -> Self {
        Self {
            active_clip: None,
            time: 0.0,
            speed: 1.0,
            looping: true,
            playing: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_skeleton_hierarchy_and_animation_evaluation() {
        let mut gltf_to_node = HashMap::new();
        gltf_to_node.insert(0, 0);
        gltf_to_node.insert(1, 1);

        let nodes = vec![
            SkeletonNode {
                name: "Root".to_string(),
                gltf_node_index: 0,
                parent: None,
                default_translation: Vec3::new(1.0, 0.0, 0.0),
                default_rotation: Quat::IDENTITY,
                default_scale: Vec3::ONE,
            },
            SkeletonNode {
                name: "Child".to_string(),
                gltf_node_index: 1,
                parent: Some(0),
                default_translation: Vec3::new(0.0, 2.0, 0.0),
                default_rotation: Quat::IDENTITY,
                default_scale: Vec3::ONE,
            },
        ];

        // Bind pose: Root at (1,0,0), Child at (1,2,0)
        let child_bind = Mat4::from_translation(Vec3::new(1.0, 2.0, 0.0));
        let skins = vec![SkinData {
            joints: vec![0, 1],
            inverse_bind_matrices: vec![
                Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0)),
                child_bind.inverse(),
            ],
            mesh_node: None,
        }];

        let mut skeleton = Skeleton::new(nodes, skins, gltf_to_node);
        // At bind pose, skin_matrices should be identity
        assert!((skeleton.skin_matrices[0][0] - Mat4::IDENTITY).abs_diff_eq(Mat4::IDENTITY * 0.0, 1e-5));
        assert!((skeleton.skin_matrices[0][1] - Mat4::IDENTITY).abs_diff_eq(Mat4::IDENTITY * 0.0, 1e-5));

        // Animate Root translating from (1,0,0) to (3,0,0) over 1.0s
        let clip = SkeletalAnimationClip {
            name: "Move".to_string(),
            duration: 1.0,
            channels: vec![NodeAnimationChannel {
                gltf_node_index: 0,
                translation: Some(KeyframeTrack {
                    times: vec![0.0, 1.0],
                    values: vec![Vec3::new(1.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0)],
                    interpolation: SkeletalInterpolation::Linear,
                }),
                rotation: None,
                scale: None,
            }],
        };

        skeleton.evaluate(Some(&clip), 0.5);
        // At t=0.5, Root moved +1.0 on X -> Child world pos is (2,2,0), delta from bind (1,2,0) is (+1,0,0)
        let deformed = skeleton.skin_matrices[0][1].transform_point3(Vec3::new(1.0, 2.0, 0.0));
        assert!(deformed.abs_diff_eq(Vec3::new(2.0, 2.0, 0.0), 1e-5));
    }

    #[test]
    fn test_step_and_quat_slerp_sampling() {
        let step_track = KeyframeTrack {
            times: vec![0.0, 1.0],
            values: vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)],
            interpolation: SkeletalInterpolation::Step,
        };
        assert_eq!(step_track.sample(0.5), Some(Vec3::ZERO));

        let q0 = Quat::IDENTITY;
        let q1 = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let rot_track = KeyframeTrack {
            times: vec![0.0, 1.0],
            values: vec![q0, q1],
            interpolation: SkeletalInterpolation::Linear,
        };
        let mid = rot_track.sample(0.5).unwrap();
        let expected = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        assert!(mid.abs_diff_eq(expected, 1e-5));
    }
}

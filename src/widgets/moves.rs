//! What moves in widgets: the cube, the digits that fall, the knob. Plain geometry.

/// How long a digit falls, in seconds.
pub const FALL: f64 = 0.6;

/// How far the digits have fallen, `None` once they are at rest. `second` is the one of the minute.
pub fn fall(second: f64) -> Option<f32> {
    (0.0..FALL).contains(&second).then(|| {
        let part = (second / FALL) as f32;
        // Slow at first, as a weight is.
        part * part * (3.0 - 2.0 * part)
    })
}

/// The leaf of a digit: the upper half of the old one goes down, then the lower half of the new one
/// opens. Whether it is the new one, and what is seen of its height.
pub fn leaf(part: f32) -> (bool, f32) {
    let height = (part.clamp(0.0, 1.0) * std::f32::consts::PI).cos();
    (height < 0.0, height.abs())
}

/// How much a knob turned when the pointer went from one place to another around its centre, as a
/// part of its run of three quarters of a turn. Nothing when it goes over the centre, where a hair is
/// half a turn.
pub fn knob_turn(center: (f32, f32), from: (f32, f32), to: (f32, f32)) -> f32 {
    use std::f32::consts::{PI, TAU};
    let angle = |p: (f32, f32)| (p.1 - center.1).atan2(p.0 - center.0);
    let turn = (angle(to) - angle(from) + PI).rem_euclid(TAU) - PI;
    let near = [from, to].map(|p| (p.0 - center.0).hypot(p.1 - center.1));
    if near.iter().any(|d| *d < 6.0) || turn.abs() > TAU * 0.3 {
        return 0.0;
    }
    turn / (TAU * 0.75)
}

type Point = (f32, f32);

/// A face of a cube of side 1: its number, three of its corners and how much light it gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub index: usize,
    /// The top left one, then the ones on its right and under it.
    pub corners: [Point; 3],
    pub light: f32,
}

/// The faces that are seen of a cube turned by `yaw`, then tipped by `pitch`, in radians. Seen from
/// so far that nothing gets smaller: each face stays a parallelogram.
pub fn cube(yaw: f32, pitch: f32) -> Vec<Face> {
    type Axis = [f32; 3];
    // Towards the outside, the right and the bottom of each face, y going down.
    const FACES: [[Axis; 3]; 6] = [
        [[0., 0., 1.], [1., 0., 0.], [0., 1., 0.]],
        [[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]],
        [[0., 0., -1.], [-1., 0., 0.], [0., 1., 0.]],
        [[-1., 0., 0.], [0., 0., 1.], [0., 1., 0.]],
        [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]],
        [[0., 1., 0.], [1., 0., 0.], [0., 0., -1.]],
    ];
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let turn = |[x, y, z]: Axis| {
        let (x, z) = (x * cy + z * sy, z * cy - x * sy);
        [x, y * cp + z * sp, z * cp - y * sp]
    };
    let face = |(index, [out, right, down]): (usize, &[Axis; 3])| {
        let [out, right, down] = [turn(*out), turn(*right), turn(*down)];
        let corner = |r: f32, d: f32| {
            let at = |i: usize| (out[i] + r * right[i] + d * down[i]) / 2.0;
            (at(0), at(1))
        };
        // The light comes from above, on the left of the one who looks.
        let light = (out[2] * 0.8 - out[0] * 0.3 - out[1] * 0.5).clamp(0.0, 1.0);
        (out[2] > 0.01).then(|| Face {
            index,
            corners: [corner(-1.0, -1.0), corner(1.0, -1.0), corner(-1.0, 1.0)],
            light,
        })
    };
    FACES.iter().enumerate().filter_map(face).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_fall_once() {
        assert_eq!(fall(0.0), Some(0.0));
        assert_eq!(fall(FALL), None);
        assert_eq!(fall(59.9), None);
        assert!(fall(0.2) < fall(0.4));
        assert_eq!(leaf(0.0), (false, 1.0));
        assert!(leaf(0.5).1 < 1e-6);
        assert_eq!(leaf(1.0), (true, 1.0));
    }

    #[test]
    fn a_knob_turns_both_ways() {
        let turn = |a, b| knob_turn((10.0, 10.0), a, b);
        // A quarter of a turn to the right is a third of the run.
        assert!((turn((10.0, 0.0), (20.0, 10.0)) - 1.0 / 3.0).abs() < 1e-5);
        assert!((turn((20.0, 10.0), (10.0, 0.0)) + 1.0 / 3.0).abs() < 1e-5);
        // Across the left, where angles start again.
        assert!((turn((0.0, 10.1), (0.0, 9.9)) - 0.0042).abs() < 1e-3);
        assert_eq!(turn((10.0, 10.0), (10.0, 10.0)), 0.0);
        // Over the centre, by steps or at once.
        assert_eq!(turn((2.0, 10.0), (9.0, 11.0)), 0.0);
        assert_eq!(turn((9.0, 11.0), (18.0, 10.0)), 0.0);
        assert_eq!(turn((2.0, 10.0), (18.0, 10.0)), 0.0);
    }

    #[test]
    fn a_cube_shows_three_faces_at_most() {
        let front = cube(0.0, 0.0);
        assert_eq!(front.len(), 1);
        assert_eq!(front[0].corners, [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5)]);
        for i in 0..200 {
            let faces = cube(i as f32 * 0.13, (i as f32 * 0.07).sin() * 0.6);
            assert!((1..=3).contains(&faces.len()));
            for f in faces {
                let [a, b, c] = f.corners;
                // Never seen from behind, which would show the picture as in a mirror.
                assert!((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0) > 0.0);
                assert!(f.corners.iter().all(|p| p.0.hypot(p.1) < 0.88));
            }
        }
    }
}

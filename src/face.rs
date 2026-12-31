//! The little face of the Agents tab: two bars for eyes, which say how the agent shown is doing.
//!
//! Where they are is only a matter of the mood and of the time. They rest most of the time:
//! `next` tells when they will have moved, so that nothing is drawn in between.

use crate::agents::State;
use std::time::Duration;

/// Half the width of the lines the eyes are made of. The radius of the face is 1 everywhere here.
pub const PEN: f32 = 0.075;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mood {
    Idle,
    Working,
    /// It needs an answer of the user.
    Asking,
    Happy,
    Sad,
    Sleepy,
}

/// The joy of something done does not last.
const JOY: Duration = Duration::from_secs(90);
const SLEEP: Duration = Duration::from_secs(600);

impl Mood {
    /// `quiet`: since the last news of any agent.
    pub fn of(state: Option<State>, quiet: Duration) -> Mood {
        match state {
            Some(State::Running) => Mood::Working,
            Some(State::Waiting) => Mood::Asking,
            _ if quiet >= SLEEP => Mood::Sleepy,
            Some(State::Failed) => Mood::Sad,
            Some(State::Done) if quiet < JOY => Mood::Happy,
            Some(State::Done) | None => Mood::Idle,
        }
    }

    /// The poses of a loop and its length in seconds. The first one, at 0, is the one at rest.
    fn poses(self) -> (&'static [Pose], f64) {
        match self {
            Mood::Idle => (
                const {
                    &[
                        pose(0.0, 0.0, 0.0, 1.0),
                        pose(2.4, 0.0, 0.0, 0.0),
                        pose(2.6, 0.0, 0.0, 1.0),
                        pose(4.5, -0.22, 0.0, 1.0),
                        pose(6.0, 0.22, -0.06, 1.0),
                        pose(7.6, 0.0, 0.0, 0.0),
                        pose(7.8, 0.0, 0.0, 1.0),
                    ]
                },
                11.0,
            ),
            // Reads two lines, then blinks.
            Mood::Working => (
                const {
                    &[
                        pose(0.0, 0.0, 0.0, 1.0),
                        pose(0.6, -0.24, 0.06, 0.9),
                        pose(1.1, 0.0, 0.06, 0.9),
                        pose(1.6, 0.24, 0.06, 0.9),
                        pose(2.1, -0.24, 0.16, 0.9),
                        pose(2.6, 0.0, 0.16, 0.9),
                        pose(3.1, 0.24, 0.16, 0.9),
                        pose(3.8, 0.0, 0.0, 0.0),
                    ]
                },
                4.4,
            ),
            Mood::Asking => (
                const {
                    &[
                        pose(0.0, 0.0, 0.0, 1.5),
                        pose(1.6, 0.0, -0.12, 1.6),
                        pose(1.8, 0.0, 0.0, 1.5),
                        pose(2.0, 0.0, -0.08, 1.6),
                        pose(2.2, 0.0, 0.0, 1.5),
                        pose(3.6, 0.0, 0.0, 0.0),
                        pose(3.8, 0.0, 0.0, 1.5),
                    ]
                },
                4.4,
            ),
            Mood::Happy => (
                const {
                    &[
                        pose(0.0, 0.0, 0.0, 1.0),
                        pose(2.0, 0.0, -0.14, 1.0),
                        pose(2.2, 0.0, 0.0, 1.0),
                        pose(2.4, 0.0, -0.08, 1.0),
                        pose(2.6, 0.0, 0.0, 1.0),
                    ]
                },
                5.0,
            ),
            Mood::Sad => (
                const {
                    &[
                        pose(0.0, 0.0, 0.1, 0.8),
                        pose(3.0, -0.12, 0.16, 0.8),
                        pose(5.0, 0.0, 0.1, 0.0),
                        pose(5.2, 0.0, 0.1, 0.8),
                    ]
                },
                8.0,
            ),
            // One eye half opens now and then.
            Mood::Sleepy => (
                const {
                    &[
                        pose(0.0, 0.0, 0.12, 0.0),
                        pose(5.0, 0.0, 0.08, 1.0),
                        pose(6.2, 0.0, 0.12, 0.0),
                    ]
                },
                9.0,
            ),
        }
    }
}

struct Pose {
    /// When the eyes start to go there.
    at: f64,
    x: f32,
    y: f32,
    /// 0 when closed.
    open: f32,
}

const fn pose(at: f64, x: f32, y: f32, open: f32) -> Pose {
    Pose { at, x, y, open }
}

/// Seconds to go from a pose to the next one.
const MOVE: f64 = 0.15;
const FRAME: f64 = 1.0 / 30.0;

/// The two eyes as lines, around the centre of the face. `time` is in seconds, on any clock;
/// without one, at rest.
pub fn eyes(mood: Mood, time: Option<f64>) -> [Vec<(f32, f32)>; 2] {
    let (poses, length) = mood.poses();
    let time = time.map_or(MOVE, |t| t.rem_euclid(length));
    let i = poses.iter().rposition(|p| p.at <= time).unwrap_or(0);
    // At rest, the first pose is reached already.
    let (from, to) = (
        &poses[i.checked_sub(1).unwrap_or(poses.len() - 1)],
        &poses[i],
    );
    let part = ((time - to.at) / MOVE).clamp(0.0, 1.0) as f32;
    let part = part * part * (3.0 - 2.0 * part);
    let mix = |a: f32, b: f32| a + (b - a) * part;
    let (x, y) = (mix(from.x, to.x), mix(from.y, to.y));
    let open = mix(from.open, to.open);
    [-1.0, 1.0].map(|side: f32| {
        let x = x + side * 0.27;
        let line: &[(f32, f32)] = match mood {
            Mood::Happy => &[
                (-0.14, 0.08),
                (-0.11, 0.0),
                (-0.06, -0.05),
                (0.0, -0.07),
                (0.06, -0.05),
                (0.11, 0.0),
                (0.14, 0.08),
            ],
            // Down on the outside.
            Mood::Sad if side < 0.0 => &[(-0.07, 0.14), (0.07, -0.14)],
            Mood::Sad => &[(-0.07, -0.14), (0.07, 0.14)],
            Mood::Sleepy if side < 0.0 => &[(-0.12, 0.0), (0.12, 0.0)],
            Mood::Sleepy => &[(-0.12, 0.0), (0.0, -0.1), (0.12, 0.0)],
            _ => &[(0.0, -0.2), (0.0, 0.2)],
        };
        let at = |&(dx, dy): &(f32, f32)| (x + dx, y + dy * open);
        line.iter().map(at).collect()
    })
}

/// How long the eyes stay where they are at `time`.
pub fn next(mood: Mood, time: f64) -> Duration {
    let (poses, length) = mood.poses();
    let time = time.rem_euclid(length);
    let moving = poses.iter().any(|p| (p.at..p.at + MOVE).contains(&time));
    let later = poses.iter().map(|p| p.at).find(|at| *at > time);
    let wait = if moving {
        FRAME
    } else {
        // A little after, for a time that was rounded down.
        later.unwrap_or(length) - time + 0.001
    };
    Duration::from_secs_f64(wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Mood; 6] = [
        Mood::Idle,
        Mood::Working,
        Mood::Asking,
        Mood::Happy,
        Mood::Sad,
        Mood::Sleepy,
    ];

    #[test]
    fn the_mood_follows_the_agent() {
        let of = |state, secs| Mood::of(state, Duration::from_secs(secs));
        assert_eq!(of(None, 5), Mood::Idle);
        assert_eq!(of(None, 3600), Mood::Sleepy);
        assert_eq!(of(Some(State::Done), 5), Mood::Happy);
        assert_eq!(of(Some(State::Done), 100), Mood::Idle);
        assert_eq!(of(Some(State::Failed), 100), Mood::Sad);
        // Long work, or a question left there, is no rest.
        assert_eq!(of(Some(State::Running), 3600), Mood::Working);
        assert_eq!(of(Some(State::Waiting), 3600), Mood::Asking);
    }

    #[test]
    fn eyes_stay_in_the_face_and_mostly_rest() {
        for mood in ALL {
            let (_, length) = mood.poses();
            let (mut time, mut frames) = (0.0, 0);
            while time < length {
                for (x, y) in eyes(mood, Some(time)).concat() {
                    assert!(x.hypot(y) + PEN < 0.85, "{mood:?} at {time}");
                }
                let wait = next(mood, time).as_secs_f64();
                assert!(wait > 0.0);
                if wait > FRAME * 1.5 {
                    // Nothing moves before the next drawing.
                    let end = time + wait - 0.002;
                    assert_eq!(eyes(mood, Some(time)), eyes(mood, Some(end)), "{mood:?}");
                }
                time += wait;
                frames += 1;
            }
            assert!(f64::from(frames) / length < 12.0, "{mood:?}: {frames}");
            assert_eq!(eyes(mood, None), eyes(mood, Some(MOVE)));
        }
    }

    #[test]
    fn a_blink_closes_the_eyes() {
        let high = |time| {
            let [eye, _] = eyes(Mood::Idle, Some(time));
            eye[1].1 - eye[0].1
        };
        assert!(high(1.0) > 0.25 && high(2.4 + MOVE + 0.01) < 0.01);
    }
}

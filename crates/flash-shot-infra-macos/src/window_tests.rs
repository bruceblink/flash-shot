use super::{WindowTarget, unpremultiply_bgra, window_target_valid};

fn target() -> WindowTarget {
    WindowTarget {
        window_id: 9,
        owner_pid: 42,
        x: -120.0,
        y: 32.0,
        width: 240.0,
        height: 160.0,
    }
}

#[test]
fn converts_premultiplied_window_pixels_to_straight_bgra() {
    let mut pixels = [10, 20, 30, 255, 5, 10, 15, 30, 1, 2, 3, 0];
    unpremultiply_bgra(&mut pixels);
    assert_eq!(pixels, [10, 20, 30, 255, 43, 85, 128, 30, 0, 0, 0, 0]);
}

#[test]
fn validates_window_identity_and_geometry() {
    let valid = target();
    assert!(window_target_valid(valid));
    for invalid in [
        WindowTarget {
            window_id: 0,
            ..valid
        },
        WindowTarget {
            owner_pid: 0,
            ..valid
        },
        WindowTarget {
            x: f64::NAN,
            ..valid
        },
        WindowTarget {
            y: f64::INFINITY,
            ..valid
        },
        WindowTarget {
            width: 0.0,
            ..valid
        },
        WindowTarget {
            height: -1.0,
            ..valid
        },
        WindowTarget {
            x: f64::MAX,
            width: f64::MAX,
            ..valid
        },
    ] {
        assert!(!window_target_valid(invalid), "{invalid:?}");
    }
}

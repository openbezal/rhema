//! How big the desk opens.

use rune::WindowHandle;

pub const USUAL: (f32, f32) = (1512.0, 945.0);
/// The smallest the desk can be made, on a screen with room for it.
pub const LEAST: (f32, f32) = (1280.0, 800.0);
/// The most that the system's own title bar and edges take.
const FRAME: (f32, f32) = (16.0, 48.0);

/// A small laptop has less room than the usual size: the desk then takes all there is beside the
/// taskbar or the Dock, and may be made that small.
pub fn fit(window: &WindowHandle) {
    let Some(display) = window.display() else { return };
    let scale = display.scale;
    let ((x, y), (w, h)) = display.work_area();
    let room = ((f64::from(w) / scale) as f32, (f64::from(h) / scale) as f32);
    let Some(least) = least_in(room) else { return };
    window.set_size_limits(Some(least), None);
    window.set_outer_frame((f64::from(x) / scale, f64::from(y) / scale), room);
}

/// The smallest size in a room that the usual size does not fit, else nothing.
fn least_in(room: (f32, f32)) -> Option<(f32, f32)> {
    let inside = (room.0 - FRAME.0, room.1 - FRAME.1);
    let fits = inside.0 >= USUAL.0 && inside.1 >= USUAL.1;
    (!fits).then(|| (LEAST.0.min(inside.0), LEAST.1.min(inside.1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_screen_lets_the_desk_be_smaller() {
        // Full HD at the usual 100% has room.
        assert_eq!(least_in((1920.0, 1032.0)), None);
        // Full HD at 125% has no room for the usual size, but for the smallest one.
        assert_eq!(least_in((1536.0, 816.0)), Some((1280.0, 768.0)));
        // Full HD at 150%, and the old 1366 by 768.
        assert_eq!(least_in((1280.0, 672.0)), Some((1264.0, 624.0)));
        assert_eq!(least_in((1366.0, 720.0)), Some((1280.0, 672.0)));
    }
}

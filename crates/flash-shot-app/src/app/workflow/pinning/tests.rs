#[cfg(test)]
mod tests {
    use super::{
        PinnedImage, is_current_pinned_window, pinned_saved_feedback_preview_frame,
        remove_pinned_window_by_id,
    };
    use crate::domain::geometry::PhysicalPoint;
    use gpui::{WindowHandle, WindowId};

    #[test]
    fn saved_feedback_preview_frame_has_valid_physical_pixels() {
        let frame = pinned_saved_feedback_preview_frame();

        assert_eq!(frame.bounds.width(), 760);
        assert_eq!(frame.bounds.height(), 480);
        assert!(frame.validate().is_ok());
        assert!(frame.pixel_at(PhysicalPoint { x: 0, y: 0 }).is_some());
        assert!(frame.pixel_at(PhysicalPoint { x: 760, y: 480 }).is_none());
    }

    #[test]
    fn closing_one_pin_removes_only_its_registered_window() {
        let first_id = WindowId::from(1_u64);
        let closing_id = WindowId::from(2_u64);
        let third_id = WindowId::from(3_u64);
        let mut windows = vec![
            WindowHandle::<PinnedImage>::new(first_id),
            WindowHandle::<PinnedImage>::new(closing_id),
            WindowHandle::<PinnedImage>::new(third_id),
        ];

        assert!(remove_pinned_window_by_id(&mut windows, closing_id));
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].window_id(), first_id);
        assert_eq!(windows[1].window_id(), third_id);
        assert!(!remove_pinned_window_by_id(&mut windows, closing_id));
    }

    #[test]
    fn active_pin_is_identified_before_nested_window_updates() {
        let active = WindowHandle::<PinnedImage>::new(WindowId::from(7_u64));
        let sibling = WindowHandle::<PinnedImage>::new(WindowId::from(8_u64));

        assert!(is_current_pinned_window(&active, active));
        assert!(!is_current_pinned_window(&sibling, active));
    }
}

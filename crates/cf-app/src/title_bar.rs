//! Windows caption integrated into the editor toolbar.
use cf_ui::{
    i18n::tr,
    theme::{Metrics, Palette},
    widgets::controls,
};
use egui::{vec2, Rect, Sense, Stroke, StrokeKind, Ui, ViewportCommand};

fn maximized(ui: &Ui) -> bool {
    ui.input(|i| i.viewport().maximized.unwrap_or(false))
}

// The main viewport and its Win32 subclass share the event-loop thread.
// Keep the right cluster anchored during synchronous native resizes.
thread_local! {
    static DRAG: std::cell::Cell<[f32; 4]> = const { std::cell::Cell::new([0.; 4]) };
}

pub fn set_drag_regions(ui: &Ui, bar: Rect, brand_end: f32, gap: Rect) {
    let scale = ui.ctx().pixels_per_point();
    DRAG.set(
        [
            brand_end,
            gap.left(),
            bar.right() - gap.right(),
            bar.bottom(),
        ]
        .map(|v| v * scale),
    );
}

pub fn is_caption(x: i32, y: i32, width: i32) -> bool {
    let [brand, left, right, height] = DRAG.get();
    (y as f32) < height
        && ((x as f32) < brand || (x as f32 >= left && ((width - x) as f32) > right))
}

pub fn buttons(ui: &mut Ui, p: &Palette, export_modal: bool) {
    use ViewportCommand::{Close, Maximized, Minimized};
    let zoomed = maximized(ui);
    ui.spacing_mut().item_spacing.x = 0.;
    for (key, command) in [
        ("toolbar.close", Close),
        (
            if zoomed {
                "toolbar.restore"
            } else {
                "toolbar.maximize"
            },
            Maximized(!zoomed),
        ),
        ("toolbar.minimize", Minimized(true)),
    ] {
        let (rect, response) =
            ui.allocate_exact_size(vec2(44., Metrics::TOOLBAR_HEIGHT), Sense::click());
        let label = tr(key);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        let active =
            response.hovered() || response.is_pointer_button_down_on() || response.has_focus();
        let close = matches!(command, Close);
        let paint = ui.painter();
        if active {
            let fill = if close { p.error } else { p.bg_hover };
            paint.rect_filled(rect.shrink2(vec2(2., 8.)), Metrics::RADIUS_SM_C, fill);
        }
        let color = if active && close {
            p.text_on_accent
        } else if active {
            p.text_primary
        } else {
            p.text_secondary
        };
        let pen = Stroke::new(1.2, color);
        let r = Rect::from_center_size(rect.center(), vec2(11., 11.));
        match command {
            Close => {
                paint.line_segment([r.left_top(), r.right_bottom()], pen);
                paint.line_segment([r.left_bottom(), r.right_top()], pen);
            }
            Maximized(false) => {
                let front = Rect::from_min_max(
                    r.left_top() + vec2(0., 2.5),
                    r.right_bottom() - vec2(2.5, 0.),
                );
                paint.rect_stroke(front.translate(vec2(2.5, -2.5)), 1, pen, StrokeKind::Inside);
                paint.rect_filled(front, 1, if active { p.bg_hover } else { p.bg_panel });
                paint.rect_stroke(front, 1, pen, StrokeKind::Inside);
            }
            Maximized(true) => {
                paint.rect_stroke(r, 2, pen, StrokeKind::Inside);
            }
            _ => {
                paint.line_segment([r.left_center(), r.right_center()], pen);
            }
        }
        // The modal backdrop covers our client-side X. Keep this system
        // action available without enabling any of the editor underneath.
        let close_over_export = close
            && export_modal
            && ui.input(|i| {
                i.pointer.primary_clicked()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|pos| rect.contains(pos))
            });
        if response.on_hover_text(label).clicked() || close_over_export {
            ui.ctx().send_viewport_cmd(command);
        }
    }
    ui.add_space(5.);
    controls::toolbar_divider(ui, p, 22.);
    ui.add_space(5.);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_excludes_controls_at_scaled_and_resized_widths() {
        DRAG.set([150., 480., 675., 72.]);
        for width in [1440, 1920] {
            assert!(is_caption(60, 36, width));
            assert!(!is_caption(240, 36, width));
            assert!(is_caption(width - 700, 36, width));
            assert!(!is_caption(width - 675, 36, width));
            assert!(!is_caption(width - 30, 36, width));
            assert!(!is_caption(60, 72, width));
        }
    }
}

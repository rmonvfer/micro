use gpui::{point, px, Bounds, ContentMask, Hsla, Pixels, TextLayout, Window, WrapBoundary};

const BLUR_RADIUS: Pixels = px(4.);
const AXIAL: f32 = 0.606_530_67;
const DIAGONAL: f32 = 0.367_879_45;
const OUTER: f32 = 0.135_335_28;
const TOTAL: f32 = 1. + 4. * (AXIAL + DIAGONAL + OUTER);

// A Gaussian sampled every two pixels, truncated to a four-pixel disc.
const KERNEL: [(f32, f32, f32); 13] = [
    (0., 0., 1.),
    (-2., 0., AXIAL),
    (2., 0., AXIAL),
    (0., -2., AXIAL),
    (0., 2., AXIAL),
    (-2., -2., DIAGONAL),
    (2., -2., DIAGONAL),
    (-2., 2., DIAGONAL),
    (2., 2., DIAGONAL),
    (-4., 0., OUTER),
    (4., 0., OUTER),
    (0., -4., OUTER),
    (0., 4., OUTER),
];

/// Paint a softened monochrome copy of a laid-out, left-aligned text block.
pub(crate) fn paint(layout: &TextLayout, region: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let clip = region.intersect(&window.content_mask().bounds);
    if clip.size.width <= px(0.) || clip.size.height <= px(0.) || color.a <= 0. {
        return;
    }
    let source = clip.dilate(BLUR_RADIUS);
    let bounds = layout.bounds();
    let height = layout.line_height();
    if height <= px(0.) || !bounds.dilate(height).intersects(&source) {
        return;
    }
    // Rotate the kernel off the pixel grid to avoid repeating vertical strokes.
    let samples = KERNEL.map(|(x, y, weight)| {
        let offset = point(px(0.8 * x - 0.6 * y), px(0.6 * x + 0.8 * y));
        (offset, color.opacity(weight / TOTAL))
    });
    let text_system = window.text_system().clone();

    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
        window.paint_layer(|window| {
            let mut top = bounds.top();
            for wrapped in layout.line_layouts() {
                let line = &wrapped.unwrapped_layout;
                let bottom = top + wrapped.size(height).height;
                if bottom + height < source.top() {
                    top = bottom;
                    continue;
                }
                if top - height > source.bottom() {
                    break;
                }

                let mut baseline = top + (height - line.ascent - line.descent) * 0.5 + line.ascent;
                let mut start_x = px(0.);
                let mut wraps = wrapped.wrap_boundaries.iter().peekable();
                for (run_ix, run) in line.runs.iter().enumerate() {
                    let font_bounds = text_system.bounding_box(run.font_id, line.font_size);
                    for (glyph_ix, glyph) in run.glyphs.iter().enumerate() {
                        if wraps
                            .next_if_eq(&&WrapBoundary { run_ix, glyph_ix })
                            .is_some()
                        {
                            baseline += height;
                            start_x = glyph.position.x;
                        }
                        if glyph.is_emoji {
                            continue;
                        }
                        let origin = point(
                            bounds.left() + glyph.position.x - start_x,
                            baseline + glyph.position.y,
                        );
                        // Font metrics are y-up relative to the baseline.
                        let glyph_extent = Bounds::from_corners(
                            point(
                                origin.x + font_bounds.left(),
                                origin.y - font_bounds.bottom(),
                            ),
                            point(origin.x + font_bounds.right(), origin.y - font_bounds.top()),
                        );
                        if !glyph_extent.intersects(&source) {
                            continue;
                        }
                        for &(offset, tint) in &samples {
                            let _ = window.paint_glyph(
                                origin + offset,
                                run.font_id,
                                glyph.id,
                                line.font_size,
                                tint,
                            );
                        }
                    }
                }
                top = bottom;
            }
        });
    });
}

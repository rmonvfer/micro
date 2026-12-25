use std::time::{Duration, Instant};

use gpui::Pixels;

const DURATION: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Default)]
pub(super) struct HeightMotion {
    width: Option<Pixels>,
    target: Pixels,
    transition: Option<(Instant, Pixels)>,
}

impl HeightMotion {
    pub(super) fn height(
        self,
        width: Pixels,
        target: Pixels,
        reduce_motion: bool,
        now: Instant,
    ) -> Pixels {
        // Follow horizontal layout immediately while the user is resizing the pane.
        if reduce_motion || self.width != Some(width) {
            target
        } else {
            self.sample(now)
        }
    }

    pub(super) fn commit(
        &mut self,
        width: Pixels,
        target: Pixels,
        reduce_motion: bool,
        now: Instant,
    ) -> bool {
        // Layout can measure several proposed widths. Only the painted width and
        // text height can change the target of an in-progress transition.
        let current = self.height(width, target, reduce_motion, now);
        if self.target != target || self.width != Some(width) || reduce_motion {
            self.width = Some(width);
            self.target = target;
            self.transition = (current != target).then_some((now, current));
        } else if self
            .transition
            .is_some_and(|(start, _)| now - start >= DURATION)
        {
            self.transition = None;
        }
        self.transition.is_some()
    }

    fn sample(self, now: Instant) -> Pixels {
        let Some((start, from)) = self.transition else {
            return self.target;
        };
        let progress = (now.duration_since(start).as_secs_f32() / DURATION.as_secs_f32()).min(1.);
        let eased = 1. - (1. - progress).powi(3);
        from + (self.target - from) * eased
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn growth_reverses_from_the_painted_height_and_respects_resize_and_reduced_motion() {
        let mut motion = HeightMotion::default();
        let start = Instant::now();
        let width = px(320.);
        assert!(!motion.commit(width, px(44.), false, start));
        assert_eq!(motion.height(width, px(100.), false, start), px(44.));
        assert!(motion.commit(width, px(100.), false, start));
        let middle = start + Duration::from_millis(60);
        let growing = motion.height(width, px(100.), false, middle);
        assert!(growing > px(44.) && growing < px(100.));
        assert!(motion.commit(width, px(44.), false, middle));
        assert_eq!(motion.height(width, px(44.), false, middle), growing);
        assert_eq!(motion.height(px(200.), px(80.), false, middle), px(80.));
        assert!(!motion.commit(px(200.), px(80.), false, middle));
        assert!(!motion.commit(px(200.), px(44.), true, middle));
        assert_eq!(motion.height(px(200.), px(44.), true, middle), px(44.));
    }
}

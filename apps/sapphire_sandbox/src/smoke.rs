//! The sandbox's visible platform check. An input only counts after the preceding color
//! was presented, so a burst of events or a loop without a surface can't finish the test.

use sapphire_platform::{DeviceClass, Event, LifecycleEvent, MouseButton, Os, TouchPhase, WindowEvent};
use sapphire_render::graph::{FrameGraph, TextureId};
use sapphire_rhi::wgpu::{self, Color};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Start,
    Pressed,
    Away,
    Returned,
    Finished,
}

#[derive(Default)]
pub(crate) struct Smoke {
    step: Step,
    shown: bool,
}

impl Smoke {
    pub fn event(&mut self, event: &Event) {
        use Step::*;
        let desktop = Os::CURRENT.device_class() == DeviceClass::Desktop;
        let step = match (self.step, event) {
            (Pressed, Event::Lifecycle { event: LifecycleEvent::WillEnterBackground, .. }) if self.shown => {
                Away
            }
            (Away, Event::Lifecycle { event: LifecycleEvent::DidEnterForeground, .. }) => Returned,
            (Pressed, Event::Window { event: WindowEvent::Minimized, .. }) if desktop && self.shown => Away,
            (Away, Event::Window { event: WindowEvent::Restored, .. }) if desktop => Returned,
            (_, Event::Touch(touch)) if touch.phase == TouchPhase::Down => self.press(),
            (_, Event::MouseButton(mouse)) if mouse.down && mouse.button == MouseButton::Left => self.press(),
            _ => return,
        };
        if step != self.step {
            self.step = step;
            self.shown = false;
        }
    }

    fn press(&self) -> Step {
        match self.step {
            Step::Start if self.shown => Step::Pressed,
            Step::Returned if self.shown => Step::Finished,
            _ => self.step,
        }
    }

    pub fn presented(&mut self) {
        if !self.shown {
            tracing::info!(target: crate::LOG_TARGET, step = ?self.step, "platform smoke presented");
            self.shown = true;
        }
    }

    pub fn complete(&self) -> bool {
        self.step == Step::Finished && self.shown
    }

    pub fn record(&self, graph: &mut FrameGraph<'_>, target: TextureId) {
        let color = match self.step {
            Step::Start => Color::BLUE,
            Step::Pressed | Step::Away => Color::WHITE,
            Step::Returned => Color::RED,
            Step::Finished => Color::GREEN,
        };
        graph.add_pass("platform smoke").write(target).record(move |ctx| {
            ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: ctx.view(target),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(color), store: wgpu::StoreOp::Store },
                })],
                timestamp_writes: ctx.timestamp_writes(),
                ..Default::default()
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sapphire_platform::{MouseButtonEvent, Timestamp, WindowId};

    #[test]
    fn a_resume_and_two_presses_need_a_presentation_between_each() {
        let timestamp = Timestamp::from_nanos(0);
        let press = Event::MouseButton(MouseButtonEvent {
            timestamp,
            window: WindowId::from_raw(1),
            button: MouseButton::Left,
            down: true,
            clicks: 1,
            x: 1.0,
            y: 1.0,
        });
        let away = Event::Lifecycle { timestamp, event: LifecycleEvent::WillEnterBackground };
        let back = Event::Lifecycle { timestamp, event: LifecycleEvent::DidEnterForeground };
        let mut smoke = Smoke::default();
        smoke.event(&press);
        assert_eq!(smoke.step, Step::Start);
        smoke.presented();
        smoke.event(&press);
        smoke.event(&away);
        smoke.event(&back);
        assert_eq!(smoke.step, Step::Pressed);
        smoke.presented();
        smoke.event(&back);
        assert_eq!(smoke.step, Step::Pressed);
        smoke.event(&away);
        smoke.event(&back);
        smoke.event(&press);
        assert_eq!(smoke.step, Step::Returned);
        smoke.presented();
        smoke.event(&press);
        assert!(!smoke.complete());
        smoke.presented();
        assert!(smoke.complete());
    }
}

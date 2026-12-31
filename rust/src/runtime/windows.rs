use super::*;
use crate::{
    drawing::{frame, ns, tint},
    native::Canvas,
};
use objc2_foundation::{NSNumber, NSObjectProtocol, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransaction,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Motion {
    None,
    Open,
    Page,
    Expand,
    Day(chrono::NaiveDate),
    Month,
    Value,
}
pub struct Identity {
    pane: Pane,
    serial: u64,
}
define_class!(
    #[unsafe(super=NSWindow)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Identity]
    pub(super) struct Window;
    unsafe impl NSObjectProtocol for Window{}
    unsafe impl NSWindowDelegate for Window{
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self,sender:&NSWindow)->bool{
            self.ivars().pane!=Pane::Settings || crate::native::finish_number_edit(sender)
        }
        #[unsafe(method(windowWillClose:))]
        fn closing(&self,_:&NSNotification){
            let (pane,id)=(self.ivars().pane,self.ivars().serial);
            post(move|app|app.dismissed(pane,id));
        }
        #[unsafe(method(windowDidResignKey:))]
        fn blur(&self,_:&NSNotification){
            if self.ivars().pane==Pane::Details {
                dismiss_on_blur(Pane::Details,self.ivars().serial);
            }
        }
        #[unsafe(method(windowDidResize:))]
        fn resized(&self,_:&NSNotification){
            if self.ivars().pane==Pane::History{
                let id=self.ivars().serial;
                post(move|a|{if a.is_window(Pane::History,id){a.resize_history()}});
            }
        }
    }
    impl Window{
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_focus(&self)->bool{true}
        #[unsafe(method(cancelOperation:))]
        fn cancel(&self,_:Option<&objc2::runtime::AnyObject>){emit(self.ivars().pane,Action::Escape);}
        #[unsafe(method(performKeyEquivalent:))]
        fn shortcut(&self,e:&NSEvent)->bool{
            if handle_key(self,self.ivars().pane,e){return objc2::runtime::Bool::YES}
            // SAFETY: allow standard key equivalents (including text editing) to propagate.
            unsafe{msg_send![super(self),performKeyEquivalent:e]}
        }
    }
);

fn handle_key(window: &NSWindow, pane: Pane, e: &NSEvent) -> bool {
    let mods = e.modifierFlags();
    let key = e
        .charactersIgnoringModifiers()
        .map(|s| s.to_string())
        .unwrap_or_default();
    if e.keyCode() == 53
        && window
            .contentView()
            .and_then(|v| v.downcast::<Canvas>().ok())
            .is_some_and(|c| c.cancel_drag())
    {
        return true;
    }
    if e.keyCode() == 53 && matches!(pane, Pane::Quota | Pane::Details) {
        emit(pane, Action::Escape);
        return true;
    }
    if mods.contains(NSEventModifierFlags::Command) {
        let a = match key.as_str() {
            "1" | "2" | "3" | "4" | "5" if pane == Pane::Settings => {
                Some(Action::Settings(usize::from(key.as_bytes()[0] - b'1')))
            }
            "," => Some(Action::Show(Pane::Settings)),
            "r" if pane != Pane::Accounts => Some(Action::Refresh(None)),
            "h" if pane == Pane::Quota => Some(Action::Show(Pane::History)),
            "w" => Some(Action::Close),
            "q" => Some(Action::Quit),
            _ => None,
        };
        if let Some(a) = a {
            if pane != Pane::Settings || crate::native::finish_number_edit(window) {
                emit(pane, a);
            }
            return true;
        }
    }
    if pane == Pane::History {
        let action = match e.keyCode() {
            123 => Some(Action::ShiftDay(-1)),
            124 => Some(Action::ShiftDay(1)),
            125 => Some(Action::ShiftDay(7)),
            126 => Some(Action::ShiftDay(-7)),
            116 => Some(Action::ShiftMonth(-1)),
            121 => Some(Action::ShiftMonth(1)),
            115 => Some(Action::Today),
            _ => None,
        };
        if let Some(a) = action {
            emit(pane, a);
            return true;
        }
    }
    false
}

// Resigning key can happen during AppKit event tracking. Only dismiss the
// same, still inactive presentation after the current event has finished.
fn dismiss_on_blur(pane: Pane, id: u64) {
    post(move |app| {
        if app.is_window(pane, id) && !app.windows[&pane].window.isKeyWindow() {
            app.close(pane)
        }
    });
}

// A nonactivating NSPanel can receive keys without activating the whole app.
// Other windows (including editors) remain normal NSWindows.
define_class!(
    #[unsafe(super=NSPanel)]
    #[thread_kind=MainThreadOnly]
    #[ivars=u64]
    struct QuotaPanel;
    unsafe impl NSObjectProtocol for QuotaPanel{}
    unsafe impl NSWindowDelegate for QuotaPanel{
        #[unsafe(method(windowDidResignKey:))]
        fn blur(&self,_:&NSNotification){dismiss_on_blur(Pane::Quota,*self.ivars());}
        #[unsafe(method(windowWillClose:))]
        fn closing(&self,_:&NSNotification){
            let id=*self.ivars();
            post(move|a|a.dismissed(Pane::Quota,id));
        }
    }
    impl QuotaPanel{
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_focus(&self)->bool{true}
        #[unsafe(method(cancelOperation:))]
        fn cancel(&self,_:Option<&objc2::runtime::AnyObject>){emit(Pane::Quota,Action::Escape);}
        #[unsafe(method(performKeyEquivalent:))]
        fn shortcut(&self,e:&NSEvent)->bool{
            if handle_key(self,Pane::Quota,e){return objc2::runtime::Bool::YES}
            // SAFETY: propagate remaining shortcuts to NSPanel.
            unsafe{msg_send![super(self),performKeyEquivalent:e]}
        }
    }
);

fn animate(layer: &CALayer, key: &str, from: f64, to: f64, duration: f64) {
    let a = CABasicAnimation::animationWithKeyPath(Some(&ns(key)));
    let curve = CAMediaTimingFunction::functionWithControlPoints(0.16, 1., 0.3, 1.);
    a.setDuration(duration);
    a.setTimingFunction(Some(&curve));
    // SAFETY: Every key path here takes an NSNumber. CA retains the values.
    unsafe {
        a.setFromValue(Some(&NSNumber::numberWithDouble(from)));
        a.setToValue(Some(&NSNumber::numberWithDouble(to)));
    }
    layer.addAnimation_forKey(&a, Some(&ns(key)));
}
fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}
fn enter(view: &NSView, mode: Motion) {
    if mode != Motion::Open || reduce_motion() {
        return;
    }
    if let Some(layer) = view.layer() {
        animate(&layer, "opacity", 0.82, 1., 0.15);
        animate(
            &layer,
            "transform.translation.y",
            if view.isFlipped() { 3. } else { -3. },
            0.,
            0.16,
        );
    }
}
pub(super) struct Shell {
    pub(super) window: Retained<NSWindow>,
    pane: Pane,
    pub(super) canvas: Retained<Canvas>,
    pub(super) serial: u64,
    pub(super) size: NSSize,
    effect: Option<Retained<CALayer>>,
    motion_ticket: u64,
}
pub(super) fn visible(mtm: MainThreadMarker, anchor: NSPoint) -> NSRect {
    let screens = NSScreen::screens(mtm);
    screens
        .iter()
        .find(|s| {
            let f = s.frame();
            anchor.x >= f.origin.x
                && anchor.x < f.origin.x + f.size.width
                && anchor.y >= f.origin.y
                && anchor.y <= f.origin.y + f.size.height
        })
        .or_else(|| NSScreen::mainScreen(mtm))
        .map(|s| s.visibleFrame())
        .unwrap_or(NSRect::new(NSPoint::default(), NSSize::new(1024., 768.)))
}
fn anchored(frame: NSRect, w: f64, h: f64, anchor: NSPoint) -> NSPoint {
    let left = frame.origin.x + 4.;
    let top = frame.origin.y + frame.size.height - 4.;
    let x = (anchor.x - w / 2.).clamp(left, (frame.origin.x + frame.size.width - w - 4.).max(left));
    let y = (anchor.y - 4.).max(frame.origin.y + h + 4.).min(top);
    NSPoint::new(x, y)
}
impl Shell {
    pub(super) fn create(
        mtm: MainThreadMarker,
        pane: Pane,
        serial: u64,
        scene: Scene,
        anchor: NSPoint,
    ) -> Self {
        let quota = pane == Pane::Quota;
        let style = if quota {
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel
        } else if pane == Pane::Details {
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable
        } else {
            let mut s = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable;
            if pane == Pane::History {
                s |= NSWindowStyleMask::Resizable;
            }
            s
        };
        let size = NSSize::new(scene.width, scene.height);
        let r = NSRect::new(NSPoint::default(), size);
        // SAFETY: each subclass is fully initialized before delegation.
        // Retained owns the balanced release when the shell is dropped.
        let window: Retained<NSWindow> = unsafe {
            if quota {
                let p = QuotaPanel::alloc(mtm).set_ivars(serial);
                let p: Retained<QuotaPanel> = msg_send![super(p),initWithContentRect:r,styleMask:style,backing:NSBackingStoreType::Buffered,defer:false];
                p.setReleasedWhenClosed(false);
                p.setDelegate(Some(ProtocolObject::from_ref(&*p)));
                p.setHidesOnDeactivate(false);
                Retained::into_super(Retained::into_super(p))
            } else {
                let w = Window::alloc(mtm).set_ivars(Identity { pane, serial });
                let w: Retained<Window> = msg_send![super(w),initWithContentRect:r,styleMask:style,backing:NSBackingStoreType::Buffered,defer:false];
                w.setReleasedWhenClosed(false);
                w.setDelegate(Some(ProtocolObject::from_ref(&*w)));
                Retained::into_super(w)
            }
        };
        window.setTitle(&ns(pane.title()));
        if pane == Pane::History {
            window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        }
        window.setExcludedFromWindowsMenu(true);
        window.setColorSpace(Some(&NSColorSpace::sRGBColorSpace()));
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        if quota {
            window.setLevel(NSStatusWindowLevel);
            window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::Transient,
            );
            window.setHasShadow(true);
            window.setOpaque(false);
            window.setMovable(false);
            window.setBackgroundColor(Some(&NSColor::clearColor()));
        } else {
            if pane == Pane::History {
                let (w, h) = history::MIN;
                window.setContentMinSize(NSSize::new(w, h));
                window.setContentMaxSize(NSSize::new(1160., 812.));
            }
            window.center();
        }
        let canvas = Canvas::new(mtm, pane, scene);
        let mut shell = Self {
            window,
            pane,
            canvas,
            serial,
            size,
            effect: None,
            motion_ticket: 0,
        };
        shell.attach(anchor, Motion::Open);
        shell
    }
    fn attach(&mut self, anchor: NSPoint, motion: Motion) {
        let w = &self.window;
        let quota = self.pane == Pane::Quota;
        let (width, height) = (self.size.width, self.size.height);
        let theme = self.canvas.theme();
        let before = w.frame();
        let old = before.origin.y + before.size.height;
        let appearance = self.canvas.appearance();
        w.setAppearance(appearance.as_deref());
        if !quota {
            w.setBackgroundColor(Some(&tint(theme.paper)));
        }
        if self.canvas.window().is_none() {
            self.canvas.setWantsLayer(true);
            self.canvas
                .setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::OnSetNeedsDisplay);

            w.setContentView(Some(&self.canvas));
        }
        if let Some(layer) = self.canvas.layer() {
            // The artwork is sRGB. Avoid 16-bit extended-range backing on wide-gamut displays.
            layer.setContentsFormat(unsafe { objc2_quartz_core::kCAContentsFormatRGBA8Uint });
            if quota {
                layer.setCornerRadius(13.);
                layer.setMasksToBounds(true);
            }
        }
        if self.pane != Pane::History || !w.isVisible() {
            w.setContentSize(self.size);
        }
        if quota {
            w.setFrameTopLeftPoint(anchored(visible(w.mtm(), anchor), width, height, anchor));
            w.invalidateShadow();
        } else if w.isVisible() {
            let top = NSPoint::new(before.origin.x, old);
            w.setFrameTopLeftPoint(top);
            let fit = w.constrainFrameRect_toScreen(w.frame(), w.screen().as_deref());
            w.setFrame_display(fit, false);
        }
        enter(&self.canvas, motion);
    }
    pub(super) fn finish_motion(&mut self, ticket: u64) {
        if self.motion_ticket == ticket {
            if let Some(old) = self.effect.take() {
                old.removeFromSuperlayer();
            }
        }
    }

    /// Animate only the selected cell, toggle, or changing part of a pane.
    /// The temporary overlay references the existing image, never snapshots
    /// secure input controls, and cannot survive the window.
    fn transition(&self, next: &Scene, mode: Motion) -> Option<Retained<CALayer>> {
        if matches!(mode, Motion::Open | Motion::None) || reduce_motion() {
            return None;
        }
        let root = self.canvas.layer()?;
        let layer = CALayer::layer();
        let color = |layer: &CALayer, c: Color| layer.setBackgroundColor(Some(&tint(c).CGColor()));
        match mode {
            Motion::Day(d) => {
                let cell = next
                    .targets
                    .iter()
                    .find(|v| v.action == Action::ShowDay(d.to_string()))?;
                layer.setFrame(frame(cell.rect.inset(1., 1.)));
                layer.setCornerRadius(5.);
                color(&layer, next.theme.accent);
                layer.setOpacity(0.);
                animate(&layer, "opacity", 0.22, 0., 0.15);
            }
            Motion::Value => {
                let (r, on) = self.canvas.changed_toggle(next)?;
                let track = rect(r.mid_x() - 19., r.mid_y() - 11., 38., 22.);
                layer.setFrame(frame(track));
                layer.setCornerRadius(11.);
                color(
                    &layer,
                    if on {
                        next.theme.accent
                    } else {
                        next.theme.line.mix(next.theme.muted, 0.18)
                    },
                );
                let thumb = CALayer::layer();
                thumb.setCornerRadius(9.);
                thumb.setFrame(frame(rect(if on { 18. } else { 2. }, 2., 18., 18.)));
                color(
                    &thumb,
                    if on {
                        next.theme.accent.contrast()
                    } else if next.theme.dark {
                        next.theme.ink
                    } else {
                        next.theme.surface
                    },
                );
                layer.addSublayer(&thumb);
                animate(
                    &thumb,
                    "transform.translation.x",
                    if on { -16. } else { 16. },
                    0.,
                    0.15,
                );
                layer.setOpacity(0.);
                animate(&layer, "opacity", 1., 0., 0.20);
            }
            Motion::Page | Motion::Month | Motion::Expand => {
                let (y, dy) = match mode {
                    Motion::Expand => {
                        let (before, after) = next
                            .targets
                            .iter()
                            .filter(|t| matches!(t.action, Action::Expand(_)))
                            .find_map(|t| {
                                let old = self.canvas.action_frame(&t.action)?;
                                ((t.rect.h - old.h).abs() > 1.).then_some((old, t.rect))
                            })?;
                        (
                            before.max_y().min(after.max_y()) - 3.,
                            (after.h - before.h).clamp(-40., 40.),
                        )
                    }
                    _ => (
                        match self.pane {
                            Pane::Settings | Pane::History => 65.,
                            Pane::Quota => 55.,
                            _ => 0.,
                        },
                        0.,
                    ),
                };
                let h = (self.size.height.min(next.height) - y).max(0.);
                if h < 1. || y < 0. || self.size.width != next.width {
                    return None;
                }
                layer.setFrame(frame(rect(0., y, next.width, h)));
                layer.setContentsRect(frame(rect(
                    0.,
                    y / self.size.height,
                    1.,
                    h / self.size.height,
                )));
                layer.setContentsScale(root.contentsScale());
                // SAFETY: the canvas draws a CGImage, and has no native text
                // fields composited into this immutable backing image.
                unsafe {
                    let old = root.contents()?;
                    layer.setContents(Some(&old));
                }
                layer.setOpacity(0.);
                animate(
                    &layer,
                    "opacity",
                    if dy == 0. { 0.58 } else { 1. },
                    0.,
                    0.14,
                );
                if dy != 0. {
                    animate(&layer, "transform.translation.y", 0., dy, 0.17);
                }
            }
            _ => return None,
        }
        root.addSublayer(&layer);
        Some(layer)
    }
    pub(super) fn replace(&mut self, scene: Scene, anchor: NSPoint, motion: Motion) -> Option<u64> {
        if self.canvas.matches(&scene) {
            return None;
        }
        self.finish_motion(self.motion_ticket);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.effect = self.transition(&scene, motion);
        CATransaction::commit();
        self.motion_ticket = self.motion_ticket.wrapping_add(1);
        let size = NSSize::new(scene.width, scene.height);
        let focus = self.canvas.focus_target();
        let reattach = self.size != size || self.canvas.theme() != scene.theme;
        self.size = size;
        self.canvas.update(scene);
        if reattach {
            self.attach(anchor, motion)
        } else {
            enter(&self.canvas, motion);
        }
        if let Some(focus) = focus {
            self.canvas.restore_focus(focus);
        }
        self.effect.as_ref().map(|_| self.motion_ticket)
    }
    pub(super) fn center_over(&self, parent: &NSWindow) {
        let f = parent.frame();
        let mut target = self.window.frame();
        target.origin = NSPoint::new(
            f.origin.x + (f.size.width - target.size.width) * 0.5,
            f.origin.y + (f.size.height - target.size.height) * 0.5,
        );
        let fit = self
            .window
            .constrainFrameRect_toScreen(target, parent.screen().as_deref());
        self.window.setFrame_display(fit, false);
    }
    pub(super) fn activate(&self) {
        if self.pane != Pane::Quota {
            let app = NSApplication::sharedApplication(self.window.mtm());
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        }
        if self.window.isMiniaturized() {
            self.window.deminiaturize(None);
        }
        self.window.makeKeyAndOrderFront(None);
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        self.window.setDelegate(None);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negative_screen_and_tight_right_edge() {
        let screen = crate::drawing::frame(rect(-1920., 26., 1920., 1030.));
        let p = anchored(screen, 390., 500., NSPoint::new(-12., 1060.));
        assert_eq!(p.x, -394.);
        assert!(p.y <= 1056.);
    }
}

//! Main-thread AppKit controls. The canvas never owns a controller or a window.
use crate::{
    drawing::{fill, font, frame, ns, tint, Art},
    runtime::emit,
    view::*,
};
use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, sel, AnyThread, DefinedClass,
    MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{
    MainThreadMarker, NSDictionary, NSNotification, NSObjectProtocol, NSPoint, NSRect,
};
use std::{
    cell::{Cell, RefCell},
    path::Path,
};

pub(crate) enum Focus {
    Button(Action),
    Slider(String),
}

// Slider actions all use Action::None. Keep the setting identity across
// rebuilds even when the target index and the threshold bounds change.
fn slider_key(scene: &Scene, tag: isize) -> Option<&str> {
    let target = scene.targets.get(tag as usize)?;
    match &target.kind {
        Native::Slider { key, min, max, .. } if target.enabled && max > min => Some(key),
        _ => None,
    }
}

/// Finish the shared text editor while its field still has its delegate.
/// This enqueues the numeric change before a tab switch or window close.
pub fn finish_number_edit(window: &NSWindow) -> bool {
    !window.firstResponder().is_some_and(|v| {
        v.downcast_ref::<NSText>()
            .is_some_and(|s| s.isFieldEditor())
    }) || window.makeFirstResponder(None)
}

/// Use the geometry that was actually drawn. Rows may have different
/// heights, section headings, or two adjacent handles in the clay theme.
fn landing(scene: &Scene, id: &str, dx: f64, dy: f64) -> (i32, Option<Rect>) {
    let items = scene
        .targets
        .iter()
        .filter_map(|t| match &t.action {
            Action::Reorder(key, height) if t.enabled => {
                Some((key.as_str(), t.rect, f64::from(*height)))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let Some(from) = items.iter().position(|i| i.0 == id) else {
        return (0, None);
    };
    let origin = items[from].1;
    let (x, y) = (origin.mid_x() + dx, origin.mid_y() + dy);
    // In the settings list, dropping beyond the rows places the item just
    // across the page boundary. Never carry this into the quota grid.
    if scene
        .targets
        .iter()
        .any(|t| t.action == Action::Settings(2))
    {
        let top = items[0].1.y;
        let bottom = items.last().unwrap().1.max_y();
        let edge = if y < top - 4. {
            Some((-1, top, -1 - from as i32))
        } else if y > bottom + 4. {
            Some((1, bottom, (items.len() - from) as i32))
        } else {
            None
        };
        if let Some((dir, at, delta)) = edge {
            if scene
                .targets
                .iter()
                .any(|t| t.enabled && t.action == Action::Page(dir))
            {
                return (delta, Some(rect(24., at - 1., scene.width - 48., 2.)));
            }
        }
    }
    let nearest = items
        .iter()
        .min_by(|a, b| (a.1.mid_y() - y).abs().total_cmp(&(b.1.mid_y() - y).abs()))
        .unwrap()
        .1
        .mid_y();
    let same_row = |r: Rect| (nearest - r.mid_y()).abs() < 2.;
    let row = items.iter().enumerate().filter(|(_, v)| same_row(v.1));
    let cols = row.clone().count();
    let (index, (_, target, height)) = row
        .min_by(|(_, a), (_, b)| (a.1.mid_x() - x).abs().total_cmp(&(b.1.mid_x() - x).abs()))
        .unwrap();
    if from == index {
        return (0, None);
    }
    let delta = index as i32 - from as i32;
    let offset = if delta > 0 { 1. } else { -1. };
    let marker = if cols > 1 {
        // A multi-account handle sits to the left of the provider mark.
        // Snap insertion markers to the column edge, independently of grip width.
        let middle = scene.width * 0.5;
        let x = match (target.mid_x() < middle, delta > 0) {
            (true, false) => 12.,
            (false, true) => scene.width - 12.,
            _ => middle,
        };
        rect(x.clamp(4., scene.width - 6.), target.y, 2., *height - 10.)
    } else {
        rect(
            24.,
            (target.mid_y() + offset * height * 0.5).clamp(1., scene.height - 3.),
            scene.width - 48.,
            2.,
        )
    };
    (delta, Some(marker))
}
pub struct HitState {
    pane: Pane,
    action: Action,
    hover: Cell<bool>,
    accent: Color,
    start: Cell<Option<NSPoint>>,
    displacement: Cell<i32>,
}
// SAFETY: all objects live exclusively on the AppKit thread. Event selectors have NSResponder signatures.
define_class!(
    #[unsafe(super=NSButton)]
    #[thread_kind=MainThreadOnly]
    #[ivars=HitState]
    pub struct Hit;
    unsafe impl NSObjectProtocol for Hit {}
    impl Hit {
        #[unsafe(method(drawRect:))]
        fn paint(&self,_:NSRect) {
            if !self.isEnabled(){return}
            let h=self.ivars();
            let size=self.bounds().size;
            let r=rect(0.,0.,size.width,size.height);
            if self.isHighlighted() || h.hover.get(){
                let alpha=if self.isHighlighted(){0.18}else{0.07};
                tint(h.accent).colorWithAlphaComponent(alpha).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame(r),6.,6.).fill();
            }
            if h.start.get().is_some(){
                tint(h.accent).colorWithAlphaComponent(0.12).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame(r),6.,6.).fill();
            }
        }
        #[unsafe(method(mouseEntered:))]
        fn entered(&self,_:&NSEvent){self.ivars().hover.set(true);NSView::setNeedsDisplay(self,true);}
        #[unsafe(method(mouseExited:))]
        fn exited(&self,_:&NSEvent){self.ivars().hover.set(false);NSView::setNeedsDisplay(self,true);}
        #[unsafe(method(pressed:))]
        fn press(&self,_:&NSButton) {
            let h=self.ivars();
            if h.pane == Pane::Settings && self.window().is_some_and(|w| !finish_number_edit(&w)) {return;}
            if let Action::Choice(key,items)=&h.action {
                choose(self,key,items);
            } else { emit(h.pane,h.action.clone()); }
        }
        #[unsafe(method(mouseDown:))]
        fn down(&self,e:&NSEvent) {
            let h=self.ivars();
            if self.isEnabled() && matches!(h.action,Action::Reorder(_, _)) {
                if let Some(window)=self.window(){window.makeFirstResponder(Some(self));}
                h.start.set(Some(e.locationInWindow()));h.displacement.set(0);
                NSView::setNeedsDisplay(self,true);
            }else{
                // SAFETY: forwards the current mouse event to NSButton's native tracking.
                unsafe{let _:()=msg_send![super(self),mouseDown:e];}
            }
        }
        #[unsafe(method(mouseDragged:))]
        fn dragged(&self,e:&NSEvent){
            let h=self.ivars();
            let (Some(start),Action::Reorder(id,_))=(h.start.get(),&h.action)else{return};
            let Some(root)=unsafe{self.superview()}.and_then(|x|x.downcast::<Canvas>().ok())else{return};
            let at=e.locationInWindow();
            let scene=root.ivars().scene.borrow();
            let (delta,mark)=landing(&scene,id,at.x-start.x,start.y-at.y);
            if h.displacement.replace(delta)!=delta{
                root.ivars().drop_at.set(mark);
                root.setNeedsDisplay(true);
            }
        }
        #[unsafe(method(mouseUp:))]
        fn up(&self,_:&NSEvent){
            let h=self.ivars();
            if h.start.get().is_some(){self.reorder(h.displacement.get())}
        }
        #[unsafe(method(keyDown:))]
        fn key(&self,e:&NSEvent){
            if matches!(self.ivars().action, Action::Reorder(..)){
                match e.keyCode(){126=>return self.reorder(-1),125=>return self.reorder(1),53=>return self.reorder(0),_=>{}}
            }
            unsafe{let _:()=msg_send![super(self),keyDown:e];}
        }
        #[unsafe(method(choose:))]
        fn picked(&self,item:&NSMenuItem){
            let h=self.ivars();
            if let Action::Choice(key,items)=&h.action {
                if let Some((_,value))=items.get(item.tag()as usize){ emit(h.pane,Action::Set(key.clone(),value.clone())) }
            }
        }
    }
);
fn choose(hit: &Hit, key: &str, items: &[(String, serde_json::Value)]) {
    let mtm = hit.mtm();
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(key));
    for (i, (name, _)) in items.iter().enumerate() {
        // SAFETY: Hit implements -choose: and outlives this synchronous menu.
        unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &ns(name),
                Some(sel!(choose:)),
                &ns(""),
            );
            item.setTag(i as isize);
            item.setTarget(Some(hit));
            menu.addItem(&item);
        }
    }
    menu.popUpMenuPositioningItem_atLocation_inView(
        None,
        NSPoint::new(0., hit.bounds().size.height),
        Some(hit),
    );
}
impl Hit {
    fn reorder(&self, delta: i32) {
        let h = self.ivars();
        h.start.set(None);
        h.displacement.set(0);
        NSView::setNeedsDisplay(self, true);
        if let Some(root) = unsafe { self.superview() }.and_then(|x| x.downcast::<Canvas>().ok()) {
            root.ivars().drop_at.set(None);
            root.setNeedsDisplay(true);
        }
        if let Action::Reorder(id, _) = &h.action {
            if delta != 0 {
                emit(h.pane, Action::Reorder(id.clone(), delta));
            }
        }
    }
    fn build(mtm: MainThreadMarker, pane: Pane, t: &Target, c: Color) -> Retained<Self> {
        let h = Self::alloc(mtm).set_ivars(HitState {
            pane,
            action: t.action.clone(),
            accent: c,
            hover: Cell::new(false),
            start: Cell::new(None),
            displacement: Cell::new(0),
        });
        let btn: Retained<Self> = unsafe { msg_send![super(h),initWithFrame:frame(t.rect)] };
        btn.setTitle(&ns(""));
        btn.setBordered(false);
        btn.setEnabled(t.enabled);
        btn.setAccessibilityLabel(Some(&ns(&t.label)));
        btn.setFocusRingType(NSFocusRingType::Exterior);
        if let Native::Toggle(v) = t.kind {
            btn.setButtonType(NSButtonType::Switch);
            btn.setState(v as isize);
        }
        if !t.hint.is_empty() {
            btn.setToolTip(Some(&ns(&t.hint)));
            btn.setAccessibilityHelp(Some(&ns(&t.hint)));
        }
        // SAFETY: action target and tracking owner are the button itself, with exact selectors.
        unsafe {
            btn.setTarget(Some(&btn));
            btn.setAction(Some(sel!(pressed:)));
            let tracking = NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::default(),
                NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveInKeyWindow
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&btn),
                None,
            );
            btn.addTrackingArea(&tracking);
        }
        btn
    }
}
// One system material for the navigation tools only. It sits behind
// the real buttons, which retain their hover, focus and accessibility.
struct GlassTools {
    plate: Retained<NSView>,
    image: Retained<NSImageView>,
    area: Rect,
    symbols: Vec<(Rect, String, Color)>,
}
impl GlassTools {
    fn create(mtm: MainThreadMarker, area: Rect, radius: f64) -> Self {
        let image = NSImageView::initWithFrame(
            NSImageView::alloc(mtm),
            frame(rect(0., 0., area.w, area.h)),
        );
        image.setAccessibilityElement(false);
        let plate: Retained<NSView> = if objc2::available!(macos = 26.0) {
            let effect =
                NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), frame(area));
            effect.setCornerRadius(radius);
            effect.setContentView(Some(&image));
            effect.into_super()
        } else {
            let effect =
                NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame(area));
            effect.setState(NSVisualEffectState::Active);
            effect.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
            effect.setMaterial(NSVisualEffectMaterial::HeaderView);
            effect.setWantsLayer(true);
            if let Some(layer) = effect.layer() {
                layer.setCornerRadius(radius);
                layer.setMasksToBounds(true);
            }
            effect.addSubview(&image);
            effect.into_super()
        };
        plate.setAccessibilityElement(false);
        Self {
            plate,
            image,
            area,
            symbols: Vec::new(),
        }
    }
    fn update(&mut self, scene: &Scene, art: &mut Art) {
        let a = self.area;
        let icons: Vec<_> = scene
            .paint
            .iter()
            .filter_map(|p| match p {
                Paint::Icon(r, id, c) if a.encloses(*r) => {
                    Some((rect(r.x - a.x, r.y - a.y, r.w, r.h), id.clone(), *c))
                }
                _ => None,
            })
            .collect();
        if self.symbols != icons {
            let img = crate::drawing::bitmap(frame(a).size, true, || {
                for (r, id, c) in &icons {
                    art.icon(*r, id, *c, false);
                }
            });
            self.image.setImage(Some(&img));
            self.symbols = icons;
        }
    }
}

pub struct Content {
    pane: Pane,
    scene: RefCell<Scene>,
    art: RefCell<Art>,
    drop_at: Cell<Option<Rect>>,
    scroll: Cell<(f64, f64)>,
    fallback: Cell<bool>,
    glass: RefCell<Option<GlassTools>>,
}
define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Content]
    pub struct Canvas;
    unsafe impl NSObjectProtocol for Canvas {}
    unsafe impl NSControlTextEditingDelegate for Canvas{
        #[unsafe(method(controlTextDidEndEditing:))]
        fn end_edit(&self,n:&NSNotification){
            let Some(f)=n.object().and_then(|o|o.downcast::<NSTextField>().ok())else{return};
            let st=self.ivars();
            let scene=st.scene.borrow();
            let Some(target)=scene.targets.get(f.tag() as usize)else{return};
            if let Native::Edit{key,numeric:true,text,..}=&target.kind{
                let v=f.stringValue().to_string();
                if &v != text {
                    // The model may reject a finite but invalid value. Restore
                    // the committed text even if no new scene is produced.
                    f.setStringValue(&ns(text));
                    if v.trim()==text {return;}
                    if let Ok(n)=v.trim().parse::<f64>() {
                        if n.is_finite() {emit(st.pane,Action::set(key,n));return;}
                    }
                    NSBeep();
                }
            }
        }
    }
    unsafe impl NSTextFieldDelegate for Canvas {}
    impl Canvas{
        #[unsafe(method(isFlipped))]
        fn flipped(&self)->bool{true}
        #[unsafe(method(isOpaque))]
        fn opaque(&self)->bool{true}
        #[unsafe(method(wantsUpdateLayer))]
        fn has_contents(&self)->bool{!self.ivars().fallback.get() && self.window().is_some()}
        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self){
            unsafe{let _:()=msg_send![super(self),viewDidChangeBackingProperties];}
            self.setNeedsDisplay(true);
        }
        #[unsafe(method(updateLayer))]
        fn update_layer(&self){
            if self.update_bitmap().is_none(){
                // AppKit drawRect: remains the fallback if allocation fails.
                self.ivars().fallback.set(true);
                self.setNeedsDisplay(true);
            }
        }
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){self.draw_scene();}
        #[unsafe(method(slid:))]
        fn slide(&self,slider:&NSSlider){
            if self.ivars().pane == Pane::Settings && self.window().is_some_and(|w| !finish_number_edit(&w)) {return;}
            let scene=self.ivars().scene.borrow();
            if let Some(Target{kind:Native::Slider{key,step,..},..})=scene.targets.get(slider.tag()as usize){
                let v=(slider.doubleValue()/step).round()*step;
                let v=match key.as_str(){
                    "style.warningPercent"=>v.clamp(2.,99.),
                    "style.dangerPercent"=>v.clamp(1.,scene.theme.warning-1.),
                    _=>v,
                };
                slider.setDoubleValue(v);
                emit(self.ivars().pane,Action::set(key,(v*1000.).round()/1000.));
            }
        }
        #[unsafe(method(scrollWheel:))]
        fn wheel(&self,e:&NSEvent){
            let st=self.ivars();
            if st.pane==Pane::Quota {
                if !e.momentumPhase().is_empty(){return}
                let (last,dy)=st.scroll.get();
                let delta=e.scrollingDeltaY();
                let at=e.timestamp();
                let accumulated=if at-last>0.24 || dy.signum()!=delta.signum(){delta}else{dy+delta};
                let threshold=if e.hasPreciseScrollingDeltas(){32.}else{1.};
                if accumulated.abs()>=threshold && at>=last{
                    st.scroll.set((at+0.24,0.));
                    emit(st.pane,Action::Page(if delta>0.{-1}else{1}));
                }else if at>=last{st.scroll.set((at,accumulated));}
            }else{
                unsafe{let _:()=msg_send![super(self),scrollWheel:e];}
            }
        }
    }
);
impl Canvas {
    fn draw_scene(&self) {
        let s = self.ivars();
        let scene = s.scene.borrow();
        s.art
            .borrow_mut()
            .render(&scene, s.glass.borrow().as_ref().map(|g| g.area));
        if let Some(r) = s.drop_at.get() {
            fill(r, scene.theme.accent, 1.);
        }
    }
    pub fn cancel_drag(&self) -> bool {
        for v in self.subviews().iter() {
            if let Some(button) = v
                .downcast_ref::<Hit>()
                .filter(|b| b.ivars().start.get().is_some())
            {
                button.reorder(0);
                return true;
            }
        }
        false
    }
    pub fn changed_toggle(&self, next: &Scene) -> Option<(Rect, bool)> {
        let previous = self.ivars().scene.borrow();
        next.targets.iter().find_map(|n| {
            let Native::Toggle(enabled) = n.kind else {
                return None;
            };
            previous
                .targets
                .iter()
                .any(|old| {
                    old.rect == n.rect
                        && old.action == n.action
                        && old.kind == Native::Toggle(!enabled)
                })
                .then_some((n.rect, enabled))
        })
    }
    pub fn action_frame(&self, action: &Action) -> Option<Rect> {
        self.ivars()
            .scene
            .borrow()
            .targets
            .iter()
            .find(|t| t.action == *action)
            .map(|t| t.rect)
    }
    fn update_bitmap(&self) -> Option<()> {
        use objc2_core_graphics::{
            kCGColorSpaceSRGB, CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace,
            CGContext, CGImageAlphaInfo, CGImageByteOrderInfo,
        };
        let layer = self.layer()?;
        let size = self.bounds().size;
        let scale = self.window()?.backingScaleFactor();
        let w = (size.width * scale).ceil() as isize;
        let h = (size.height * scale).ceil() as isize;
        if w <= 0 || h <= 0 || w > 6144 || h > 6144 {
            return None;
        }
        // SAFETY: Core Graphics allocates the planes and stride. BGRA8 in
        // sRGB matches the artwork, at the window's current backing scale.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
        let color = CGImageByteOrderInfo::Order32Little.0 | CGImageAlphaInfo::PremultipliedFirst.0;
        let bitmap = unsafe {
            CGBitmapContextCreate(
                std::ptr::null_mut(),
                w as usize,
                h as usize,
                8,
                0,
                Some(&space),
                color,
            )
        }?;
        CGContext::translate_ctm(Some(&bitmap), 0., h as f64);
        CGContext::scale_ctm(Some(&bitmap), scale, -scale);
        let ctx = NSGraphicsContext::graphicsContextWithCGContext_flipped(&bitmap, true);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&ctx));
        self.draw_scene();
        NSGraphicsContext::restoreGraphicsState_class();
        let img = CGBitmapContextCreateImage(Some(&bitmap))?;
        layer.setContentsScale(scale);
        // SAFETY: CALayer.contents accepts a CGImageRef and retains it.
        unsafe {
            let object = std::ptr::from_ref(&*img).cast::<objc2::runtime::AnyObject>();
            layer.setContents(Some(&*object));
        }
        Some(())
    }
    pub fn new(mtm: MainThreadMarker, pane: Pane, scene: Scene) -> Retained<Self> {
        let r = frame(rect(0., 0., scene.width, scene.height));
        let view = Self::alloc(mtm).set_ivars(Content {
            pane,
            scene: RefCell::new(scene),
            art: RefCell::default(),
            drop_at: Cell::new(None),
            scroll: Cell::new((0., 0.)),
            fallback: Cell::new(false),
            glass: RefCell::default(),
        });
        let view: Retained<Self> = unsafe { msg_send![super(view),initWithFrame:r] };
        let dark = view.ivars().scene.borrow().theme.dark;
        // SAFETY: these exported appearance names exist on every supported macOS version.
        let name = unsafe {
            if dark {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            }
        };
        view.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
        view.build(0);
        view
    }
    fn build(&self, skip: usize) {
        let mtm = self.mtm();
        let st = self.ivars();
        let scene = st.scene.borrow();
        let t = scene.theme;
        if t.style == Style::Glass && st.pane == Pane::Quota {
            let workspace = NSWorkspace::sharedWorkspace();
            let mut glass = st.glass.borrow_mut();
            if !workspace.accessibilityDisplayShouldIncreaseContrast()
                && !workspace.accessibilityDisplayShouldReduceTransparency()
            {
                if let Some((r, rad)) = scene.paint.iter().find_map(|p| match p {
                    Paint::Glass(r, rad, _) => Some((*r, *rad)),
                    _ => None,
                }) {
                    let tools = glass.get_or_insert_with(|| {
                        let g = GlassTools::create(mtm, r, rad);
                        self.addSubview_positioned_relativeTo(
                            &g.plate,
                            NSWindowOrderingMode::Below,
                            None,
                        );
                        g
                    });
                    tools.update(&scene, &mut st.art.borrow_mut());
                }
            } else if let Some(tools) = glass.take() {
                tools.plate.removeFromSuperview();
            }
        }
        for (i, spec) in scene.targets.iter().enumerate().skip(skip) {
            let r = spec.rect;
            match &spec.kind {
                Native::Edit {
                    key,
                    text,
                    placeholder,
                    secret,
                    numeric,
                } => {
                    let field: Retained<NSTextField> = if *secret {
                        NSSecureTextField::new(mtm).into_super()
                    } else {
                        NSTextField::new(mtm)
                    };
                    field.setTag(i as isize);
                    field.setEnabled(spec.enabled);
                    field.setEditable(true);
                    field.setSelectable(true);
                    field.setBezeled(false);
                    field.setBordered(false);
                    field.setDrawsBackground(false);
                    field.setFocusRingType(NSFocusRingType::Exterior);
                    field.setFont(Some(&font(
                        t.style,
                        if *numeric { Face::Digit } else { Face::Body },
                        13.,
                    )));
                    field.setTextColor(Some(&tint(t.ink)));
                    field.setUsesSingleLineMode(true);
                    field.setAlignment(if *numeric {
                        NSTextAlignment::Center
                    } else {
                        NSTextAlignment::Left
                    });
                    field.setFrame(frame(rect(r.x + 7., r.mid_y() - 9., r.w - 14., 19.)));
                    // SAFETY: the named AppKit attribute takes an NSColor.
                    let placeholder = unsafe {
                        let attrs = NSDictionary::from_slices(
                            &[NSForegroundColorAttributeName],
                            &[&*tint(t.muted) as &objc2::runtime::AnyObject],
                        );
                        objc2_foundation::NSAttributedString::initWithString_attributes(
                            objc2_foundation::NSAttributedString::alloc(),
                            &ns(placeholder),
                            Some(&attrs),
                        )
                    };
                    field.setPlaceholderAttributedString(Some(&placeholder));
                    if !secret {
                        field.setStringValue(&ns(text));
                    }
                    field.setAccessibilityLabel(Some(&ns(&spec.label)));
                    field.setAccessibilityIdentifier(Some(&ns(key)));
                    if *numeric {
                        unsafe {
                            field.setDelegate(Some(ProtocolObject::from_ref(self)));
                        }
                    }
                    self.addSubview(&field);
                }
                Native::Slider {
                    key,
                    value,
                    min,
                    max,
                    step,
                } => {
                    let slider = crate::native_slider::Slider::new_control(mtm, frame(r), t, *step);
                    slider.setEnabled(spec.enabled && max > min);
                    slider.setTrackFillColor(Some(&tint(t.accent)));
                    slider.setTag(i as isize);
                    slider.setMinValue(*min);
                    slider.setMaxValue(*max);
                    slider.setDoubleValue(*value);
                    slider.setContinuous(false);
                    slider.setAccessibilityIdentifier(Some(&ns(key)));
                    slider.setAccessibilityLabel(Some(&ns(&spec.label)));
                    unsafe {
                        slider.setTarget(Some(self));
                        slider.setAction(Some(sel!(slid:)));
                    }
                    self.addSubview(&slider);
                }
                _ => {
                    let button = Hit::build(mtm, st.pane, spec, t.accent);
                    button.setTag(i as isize);
                    self.addSubview(&button);
                }
            }
        }
        for (r, desc) in &scene.notes {
            let label = NSTextField::labelWithString(&ns(""), mtm);
            label.setFrame(frame(*r));
            label.setDrawsBackground(false);
            label.setToolTip(Some(&ns(desc)));
            label.setAccessibilityElement(true);
            label.setAccessibilityLabel(Some(&ns(desc)));
            label.setAccessibilityHelp(Some(&ns(desc)));
            self.addSubview(&label);
        }
    }
    pub fn page_after(&self, delta: i32) -> Option<usize> {
        self.ivars().scene.borrow().page_after(delta)
    }
    pub fn theme(&self) -> Theme {
        self.ivars().scene.borrow().theme
    }
    pub fn matches(&self, scene: &Scene) -> bool {
        *self.ivars().scene.borrow() == *scene
    }
    /// The window keeps its backing store, native image cache and keyboard
    /// focus. In a month, most controls only change names or selection state.
    pub fn update(&self, next: Scene) {
        let st = self.ivars();
        let (same, appearance, skip) = {
            let old = st.scene.borrow();
            let same = old.theme == next.theme;
            let skip = if same {
                old.targets
                    .iter()
                    .zip(&next.targets)
                    .take_while(|(a, b)| {
                        a.rect == b.rect && a.action == b.action && a.kind == b.kind
                    })
                    .count()
            } else {
                0
            };
            (same, old.theme.dark != next.theme.dark, skip)
        };
        // The optional material is not a target. The controls keep their
        // original scene indices even across a change of appearance.
        if !same {
            if let Some(g) = st.glass.borrow_mut().take() {
                g.plate.removeFromSuperview();
            }
        }
        let views = self.subviews();
        let plate = st
            .glass
            .borrow()
            .as_ref()
            .map(|g| Retained::as_ptr(&g.plate));
        for (i, view) in views
            .iter()
            .filter(|v| Some(Retained::as_ptr(v)) != plate)
            .enumerate()
        {
            if i >= skip {
                if let Some(edit) = view.downcast_ref::<NSTextField>() {
                    if edit.isEditable() {
                        // SAFETY: detach before the scene changes, preventing a stale numeric field commit.
                        unsafe {
                            edit.setDelegate(None);
                        }
                    }
                }
                view.removeFromSuperviewWithoutNeedingDisplay();
                continue;
            }
            let target = &next.targets[i];
            let old = st.scene.borrow();
            if old.targets[i] == *target {
                continue;
            }
            if let Some(edit) = view.downcast_ref::<NSTextField>() {
                edit.setEnabled(target.enabled);
                edit.setAccessibilityLabel(Some(&ns(&target.label)));
            } else if let Some(slider) = view.downcast_ref::<NSSlider>() {
                slider.setEnabled(target.enabled && slider.maxValue() > slider.minValue());
                slider.setAccessibilityLabel(Some(&ns(&target.label)));
            } else if let Ok(button) = view.downcast::<Hit>() {
                button.setEnabled(target.enabled);
                button.setAccessibilityLabel(Some(&ns(&target.label)));
                let hint = (!target.hint.is_empty()).then(|| ns(&target.hint));
                button.setToolTip(hint.as_deref());
                button.setAccessibilityHelp(hint.as_deref());
            }
        }
        if !same {
            *st.art.borrow_mut() = Art::default();
        }
        if appearance {
            let name = unsafe {
                if next.theme.dark {
                    NSAppearanceNameDarkAqua
                } else {
                    NSAppearanceNameAqua
                }
            };
            self.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
        }
        st.drop_at.set(None);
        *st.scene.borrow_mut() = next;
        self.build(skip);
        self.setNeedsDisplay(true);
    }
    pub fn focus_target(&self) -> Option<Focus> {
        let responder = self.window()?.firstResponder()?;
        if let Some(hit) = responder.downcast_ref::<Hit>() {
            return Some(Focus::Button(hit.ivars().action.clone()));
        }
        let slider = responder.downcast_ref::<NSSlider>()?;
        slider_key(&self.ivars().scene.borrow(), slider.tag())
            .map(|key| Focus::Slider(key.to_owned()))
    }
    pub fn restore_focus(&self, focus: Focus) {
        let Some(window) = self.window() else { return };
        let candidate = self.subviews().iter().find(|view| match &focus {
            Focus::Button(action) => view
                .downcast_ref::<Hit>()
                .is_some_and(|hit| hit.ivars().action == *action),
            Focus::Slider(key) => view.downcast_ref::<NSSlider>().is_some_and(|slider| {
                slider_key(&self.ivars().scene.borrow(), slider.tag()) == Some(key.as_str())
            }),
        });
        if let Some(control) = candidate {
            window.makeFirstResponder(Some(&control));
        }
    }
    pub fn inputs(&self) -> serde_json::Value {
        let scene = self.ivars().scene.borrow();
        let mut result = serde_json::json!({});
        for v in self.subviews().iter() {
            if let Ok(field) = v.downcast::<NSTextField>() {
                if !field.isEditable() {
                    continue;
                }
                if let Some(Target {
                    kind: Native::Edit { key, .. },
                    ..
                }) = scene.targets.get(field.tag() as usize)
                {
                    result[key] = field.stringValue().to_string().into();
                }
            }
        }
        result
    }
    pub fn snapshot(&self, path: &Path) -> std::io::Result<()> {
        let r = self.bounds();
        self.layoutSubtreeIfNeeded();
        let rep = self
            .bitmapImageRepForCachingDisplayInRect(r)
            .ok_or_else(|| std::io::Error::other("无法建立位图"))?;
        self.cacheDisplayInRect_toBitmapImageRep(r, &rep);
        // SAFETY: empty properties is valid for PNG output.
        let bytes = unsafe {
            rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
        }
        .ok_or_else(|| std::io::Error::other("无法导出位图"))?;
        use std::io::Write;
        let mut pending = tempfile::NamedTempFile::new_in(
            path.parent().ok_or(std::io::ErrorKind::InvalidInput)?,
        )?;
        pending.write_all(&bytes.to_vec())?;
        pending.persist_noclobber(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;
    #[test]
    fn slider_focus_follows_the_setting_across_rebuilds() {
        let settings = crate::settings::Settings {
            tab: 1,
            isolated: true,
            ..Default::default()
        };
        let scene = |warning| {
            let cfg = serde_json::json!({"style":{"warningPercent":warning}});
            settings.scene(
                Theme::from_config(&cfg, false),
                &cfg,
                &serde_json::Value::Null,
                0,
            )
        };
        let old = scene(45.);
        let key = "style.dangerPercent";
        let index = (0..old.targets.len() as isize)
            .find(|&i| slider_key(&old, i) == Some(key))
            .unwrap();
        let mut next = scene(46.);
        next.targets.rotate_left(1);
        let matching = (0..next.targets.len() as isize)
            .filter(|&i| slider_key(&next, i) == Some(key))
            .collect::<Vec<_>>();
        assert_eq!(matching, [index - 1]); // Ignore the numeric field with the same key.
        next.targets[matching[0] as usize].enabled = false;
        assert_eq!(slider_key(&next, matching[0]), None);
        assert_eq!(slider_key(&scene(2.), index), None); // No adjustable range.
        assert_eq!(slider_key(&old, -1), None);
    }
    #[test]
    fn service_drag_can_cross_only_a_real_page_boundary() {
        let mut scene = Scene::new(792., 600., Theme::new(Style::Clay, false));
        scene.hit(rect(10., 10., 70., 30.), "服务与账户", Action::Settings(2));
        for (id, y) in [("a", 115.), ("b", 165.)] {
            scene.hit(rect(20., y, 35., 50.), id, Action::Reorder(id.into(), 50));
        }
        assert_eq!(landing(&scene, "a", 0., -49.), (0, None));
        assert_eq!(landing(&scene, "a", 0., 100.).0, 1);
        scene.hit(rect(340., 240., 32., 32.), "上一页", Action::Page(-1));
        scene.hit(rect(426., 240., 32., 32.), "下一页", Action::Page(1));
        assert_eq!(landing(&scene, "a", 0., -23.), (0, None));
        assert_eq!(landing(&scene, "a", 0., -49.).0, -1);
        assert_eq!(landing(&scene, "b", 0., -89.).0, -2);
        assert_eq!(landing(&scene, "b", 0., 45.).0, 1);
        assert_eq!(landing(&scene, "a", 0., 100.).0, 2);
        scene.targets.last_mut().unwrap().enabled = false;
        assert_eq!(landing(&scene, "b", 0., 45.), (0, None));
        scene.targets.remove(0); // Quota grid uses its own geometry, even with a pager.
        assert_eq!(landing(&scene, "a", 0., -49.), (0, None));
    }
    #[test]
    fn reorder_uses_actual_variable_height_rows_and_columns() {
        let mut c = Scene::new(390., 510., Theme::new(Style::Clay, false));
        for (id, x, y, h) in [
            ("a", 17., 80., 70),
            ("b", 17., 205., 164),
            ("c", 17., 315., 64),
            ("d", 196., 315., 64),
        ] {
            c.hit(rect(x, y, 29., 34.), id, Action::Reorder(id.into(), h));
        }
        assert_eq!(landing(&c, "a", 0., 110.).0, 1);
        assert_eq!(landing(&c, "a", 0., 230.).0, 2);
        assert_eq!(landing(&c, "c", 160., 0.).0, 1);
        assert_eq!(landing(&c, "d", -176., 9.).0, -1);
        assert_eq!(landing(&c, "d", -100., -1000.).0, -3);
        assert_eq!(landing(&c, "b", 0., 0.), (0, None));
        assert_eq!(landing(&c, "deleted", 0., 100.), (0, None));
    }
}

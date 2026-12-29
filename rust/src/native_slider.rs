//! Preserve NSSlider event, VoiceOver and keyboard behavior with a theme track.
//! Only the track and thumb are drawn here. All sizes are local to this control.
use crate::{
    drawing::{border, fill},
    view::*,
};
use objc2::{define_class, msg_send, rc::Retained, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSRect};

pub(crate) struct Palette {
    theme: Theme,
    step: f64,
}
define_class!(
    #[unsafe(super=NSSlider)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Palette]
    pub(crate) struct Slider;
    unsafe impl NSObjectProtocol for Slider {}
    impl Slider{
        #[unsafe(method(drawRect:))]
        fn paint(&self,_dirty:NSRect){
            let s=self.bounds().size;
            let t=self.ivars().theme;
            let w=(s.width-20.).max(0.);
            let d=self.maxValue()-self.minValue();
            let portion=if d>0.{((self.doubleValue()-self.minValue())/d).clamp(0.,1.)}else{0.};
            let y=(s.height*0.5).round();
            let x=10.+(w*portion*2.).round()/2.;
            let active=if self.isEnabled(){t.accent}else{t.muted};
            let track=t.line.mix(t.muted,0.19);
            fill(rect(7.,y-2.5,w+6.,5.),track,2.5);
            fill(rect(7.,y-2.5,x-4.,5.),active,2.5);
            let thumb=rect(x-8.,y-8.,16.,16.);
            fill(thumb,t.surface,8.);
            border(thumb,active,8.,2.);
            if self.isHighlighted(){fill(rect(x-3.,y-3.,6.,6.),active,3.);}
        }
        #[unsafe(method(keyDown:))]
        fn key(&self,e:&NSEvent){
            let dir=match e.keyCode(){123|125=>-1.,124|126=>1.,_=>{
                // SAFETY: forward the original key event to the superclass.
                unsafe{let _:()=msg_send![super(self),keyDown:e];}return
            }};
            let v=(self.doubleValue()+dir*self.ivars().step).clamp(self.minValue(),self.maxValue());
            self.setDoubleValue(v);
            if let Some(action)=self.action(){
                // SAFETY: the selector is the owning Canvas's slid: action.
                unsafe{self.sendAction_to(Some(action),self.target().as_deref());}
            }
        }
    }
);
impl Slider {
    pub fn new_control(
        mtm: MainThreadMarker,
        frame: NSRect,
        t: Theme,
        step: f64,
    ) -> Retained<Self> {
        let h = Self::alloc(mtm).set_ivars(Palette { theme: t, step });
        // SAFETY: initialize an NSSlider with a valid NSRect.
        unsafe { msg_send![super(h),initWithFrame:frame] }
    }
}

//! AppKit rendering. Small images are retained only for a live view. No layer per glyph.
use crate::view::*;
use objc2::{rc::Retained, runtime::AnyObject, AnyThread};
use objc2_app_kit::*;
use objc2_foundation::{NSData, NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::collections::HashMap;

pub fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}
pub fn frame(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.w, r.h))
}
pub fn tint(c: Color) -> Retained<NSColor> {
    let part = |i: u32| ((c.0 >> i) & 255) as f64 / 255.;
    NSColor::colorWithSRGBRed_green_blue_alpha(part(16), part(8), part(0), 1.)
}

pub fn font(style: Style, face: Face, size: f64) -> Retained<NSFont> {
    if (matches!(style, Style::Ink | Style::Clay) && face == Face::Title)
        || (style == Style::Clay && face == Face::Name)
    {
        let name = if face == Face::Name {
            "Georgia-Bold"
        } else {
            "Songti SC Bold"
        };
        if let Some(font) = NSFont::fontWithName_size(&ns(name), size) {
            return font;
        }
    }
    let weight = match face {
        Face::Body => 0.,
        Face::Digit | Face::Medium => 0.23,
        Face::Strong | Face::Name | Face::Number => 0.3,
        Face::Title => 0.4,
    };
    if matches!(face, Face::Number | Face::Digit) {
        NSFont::monospacedDigitSystemFontOfSize_weight(size, weight)
    } else {
        NSFont::systemFontOfSize_weight(size, weight)
    }
}
fn attributes(f: &NSFont, c: Color) -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: AppKit owns these named keys. Their value types are NSFont and NSColor.
    unsafe {
        NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[f as &AnyObject, &*tint(c)],
        )
    }
}
pub fn measure(style: Style, face: Face, size: f64, s: &str) -> NSSize {
    let a = attributes(&font(style, face, size), Color(0));
    // SAFETY: the dictionary has the AppKit types documented for NSStringDrawing.
    unsafe { ns(s).sizeWithAttributes(Some(&a)) }
}
pub fn write(r: Rect, style: Style, s: &str, face: Face, mut size: f64, c: Color, align: Align) {
    if r.w < 1. || s.is_empty() {
        return;
    }
    let mut a = attributes(&font(style, face, size), c);
    let mut text = ns(s);
    // SAFETY: draws synchronously into the current AppKit context with typed attributes.
    unsafe {
        let mut metrics = text.sizeWithAttributes(Some(&a));
        if metrics.width > r.w + 0.5 && size > 11. {
            size = (size * r.w / metrics.width).max(11.);
            a = attributes(&font(style, face, size), c);
            metrics = text.sizeWithAttributes(Some(&a));
        }
        if metrics.width > r.w + 0.8 {
            let parts = s.char_indices().map(|(i, _)| i).collect::<Vec<_>>();
            let mut range = 0..parts.len();
            while range.end.saturating_sub(range.start) > 1 {
                let i = range.start + (range.end - range.start) / 2;
                let candidate = ns(&format!("{}…", &s[..parts[i]]));
                if candidate.sizeWithAttributes(Some(&a)).width <= r.w {
                    range.start = i
                } else {
                    range.end = i
                }
            }
            text = ns(&format!("{}…", &s[..parts[range.start]]));
            metrics = text.sizeWithAttributes(Some(&a));
            if metrics.width > r.w + 1. {
                return;
            }
        }
        let x = match align {
            Align::Center => r.mid_x() - metrics.width / 2.,
            Align::Left => r.x,
            Align::Right => r.max_x() - metrics.width,
        };
        text.drawAtPoint_withAttributes(
            NSPoint::new(
                (x * 2.).round() / 2.,
                (r.mid_y() - metrics.height / 2.).round(),
            ),
            Some(&a),
        );
    }
}
fn round(r: Rect, radius: f64) -> Retained<NSBezierPath> {
    let v = radius.min(r.h / 2.).min(r.w / 2.);
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame(r), v, v)
}
pub fn fill(r: Rect, c: Color, radius: f64) {
    tint(c).setFill();
    if radius > 0. {
        round(r, radius).fill()
    } else {
        NSBezierPath::fillRect(frame(r))
    }
}
pub fn border(r: Rect, c: Color, radius: f64, width: f64) {
    let path = round(r.inset(width / 2., width / 2.), radius);
    tint(c).setStroke();
    path.setLineWidth(width);
    path.stroke();
}
fn glyph(id: &str) -> Option<&'static str> {
    Some(match id {
        "workbuddy" => include_str!("../../Resources/TheSVG/workbuddy.svg"),
        "codex" => include_str!("../../Resources/TheSVG/codex.svg"),
        "opencode" => include_str!("../../Resources/TheSVG/opencode.svg"),
        "claude" => include_str!("../../Resources/TheSVG/claude.svg"),
        "trae" => include_str!("../../Resources/TheSVG/trae.svg"),
        "doubao" => include_str!("../../Resources/TheSVG/doubao.svg"),
        "deepseek" => include_str!("../../Resources/TheSVG/deepseek.svg"),
        _ => return None,
    })
}
fn source(id: &str, mark: bool) -> Option<Retained<NSImage>> {
    if !mark {
        return NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(id), None);
    }
    let svg = glyph(id)?;
    let part;
    let bytes = if id == "workbuddy" {
        // Use only the face and both eyes from the supplied app tile.
        let paths = svg
            .lines()
            .filter(|l| {
                l.starts_with("<path ") || (l.starts_with("<rect ") && l.contains("transform="))
            })
            .collect::<String>();
        part = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 -8 344 344">{paths}</svg>"#
        );
        part.as_bytes()
    } else {
        svg.as_bytes()
    };
    NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))
}
// Draw the bundled color icon directly. Service marks use the tinting path below.
pub fn app_icon(r: Rect) {
    if let Some(img) = NSImage::imageNamed(&ns("AppIcon")) {
        blit(&img, r);
    }
}
pub fn blit(img: &NSImage, r: Rect) {
    // SAFETY: no untyped drawing hints, use the full source rectangle.
    unsafe {
        img.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
            frame(r),
            NSRect::default(),
            NSCompositingOperation::SourceOver,
            1.,
            true,
            None,
        )
    }
}
#[allow(deprecated)]
pub fn bitmap(size: NSSize, flipped: bool, draw: impl FnOnce()) -> Retained<NSImage> {
    let img = NSImage::initWithSize(NSImage::alloc(), size);
    img.lockFocusFlipped(flipped);
    draw();
    img.unlockFocus();
    img
}
fn image(id: &str, mark: bool, color: Color, side: f64) -> Option<Retained<NSImage>> {
    let img = source(id, mark)?;
    let dims = img.size();
    if dims.width <= 0. || dims.height <= 0. {
        return None;
    }
    let s = side / dims.width.max(dims.height);
    let (w, h) = (s * dims.width, s * dims.height);
    Some(bitmap(NSSize::new(side, side), false, || {
        blit(&img, rect((side - w) * 0.5, (side - h) * 0.5, w, h));
        tint(color).setFill();
        NSRectFillUsingOperation(
            frame(rect(0., 0., side, side)),
            NSCompositingOperation::SourceIn,
        );
    }))
}

#[derive(Default)]
pub struct Art {
    icons: HashMap<(String, bool, Color, u32), Retained<NSImage>>,
}
impl Art {
    pub fn icon(&mut self, area: Rect, id: &str, c: Color, mark: bool) {
        let n = area.w.min(area.h).round();
        if n < 1. {
            return;
        }
        let k = (id.to_owned(), mark, c, n as u32);
        if !self.icons.contains_key(&k) {
            if let Some(i) = image(id, mark, c, n) {
                if self.icons.len() >= 64 {
                    self.icons.clear();
                }
                self.icons.insert(k.clone(), i);
            }
        }
        if let Some(i) = self.icons.get(&k) {
            blit(
                i,
                rect(
                    (area.mid_x() - n / 2.).round(),
                    (area.mid_y() - n / 2.).round(),
                    n,
                    n,
                ),
            )
        } else {
            write(
                area,
                Style::Forest,
                &id.chars().take(1).collect::<String>().to_uppercase(),
                Face::Strong,
                n * 0.72,
                c,
                Align::Center,
            )
        }
    }
    pub fn render(&mut self, scene: &Scene, tools: Option<Rect>) {
        fill(
            rect(0., 0., scene.width, scene.height),
            scene.theme.paper,
            0.,
        );
        for item in &scene.paint {
            match item {
                Paint::Box(r, c, rad) => fill(*r, *c, *rad),
                Paint::Frame(r, c, rad, w) => border(*r, *c, *rad, *w),
                Paint::Text(r, s, f, z, c, align) => {
                    write(*r, scene.theme.style, s, *f, *z, *c, *align)
                }
                Paint::AppIcon(r) => app_icon(*r),
                Paint::Icon(r, id, c) => {
                    if !tools.is_some_and(|a| a.encloses(*r)) {
                        self.icon(*r, id, *c, false)
                    }
                }
                Paint::Mark(r, id, c) => self.icon(*r, id, *c, true),
                Paint::Ring(r, c, v, w) => {
                    if *v <= 0. {
                        continue;
                    }
                    let path = NSBezierPath::bezierPath();
                    path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(
                        NSPoint::new(r.mid_x(), r.mid_y()),
                        (r.h.min(r.w) - w) * 0.5,
                        -90.,
                        -90. + 360. * v.min(1.),
                        false,
                    );
                    tint(*c).setStroke();
                    path.setLineWidth(*w);
                    path.setLineCapStyle(NSLineCapStyle::Round);
                    path.stroke();
                }
                Paint::Path(points, color, w) => {
                    let path = NSBezierPath::bezierPath();
                    for (i, (x, y)) in points.iter().enumerate() {
                        let p = NSPoint::new(*x, *y);
                        if i == 0 {
                            path.moveToPoint(p)
                        } else {
                            path.lineToPoint(p)
                        }
                    }
                    tint(*color).setStroke();
                    path.setLineWidth(*w);
                    path.setLineCapStyle(NSLineCapStyle::Round);
                    path.stroke();
                }
                Paint::Hatch(r, c) => {
                    NSGraphicsContext::saveGraphicsState_class();
                    round(*r, 6.).addClip();
                    tint(*c).setStroke();
                    let mut x = r.x - r.h;
                    while x < r.max_x() {
                        NSBezierPath::strokeLineFromPoint_toPoint(
                            NSPoint::new(x, r.max_y()),
                            NSPoint::new(x + r.h, r.y),
                        );
                        x += 5.;
                    }
                    NSGraphicsContext::restoreGraphicsState_class();
                }
                Paint::Polygon(points, color) => {
                    let path = NSBezierPath::bezierPath();
                    for (i, (x, y)) in points.iter().enumerate() {
                        let p = NSPoint::new(*x, *y);
                        if i == 0 {
                            path.moveToPoint(p)
                        } else {
                            path.lineToPoint(p)
                        }
                    }
                    path.closePath();
                    tint(*color).setFill();
                    path.fill();
                }
                Paint::Glass(r, rad, c) => {
                    if tools.is_none() {
                        fill(*r, *c, *rad)
                    }
                }
            }
        }
    }
}

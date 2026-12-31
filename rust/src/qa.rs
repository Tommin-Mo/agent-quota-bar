//! Explicit offline rendering. Does not launch a tray icon or schedule background tasks.
use crate::{history, native::Canvas, view::*};
use objc2::{rc::autoreleasepool, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};
use std::path::Path;
use std::time::Instant;

fn grab(
    mtm: MainThreadMarker,
    pane: Pane,
    scene: Scene,
    dir: &Path,
    name: &str,
) -> std::io::Result<()> {
    autoreleasepool(|_| {
        let rect = NSRect::new(NSPoint::default(), NSSize::new(scene.width, scene.height));
        let start = Instant::now();
        // SAFETY: we own the offscreen window and disable NSWindow's balanced close release.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        let screen = Canvas::new(mtm, pane, scene);
        window.setContentView(Some(&screen));
        screen.layoutSubtreeIfNeeded();
        let built = start.elapsed();
        screen.snapshot(&dir.join(format!("{name}.png")))?;
        println!(
            "{name} setup={:.2}ms raster+png={:.2}ms",
            built.as_secs_f64() * 1000.,
            (start.elapsed() - built).as_secs_f64() * 1000.
        );
        window.close();
        Ok(())
    })
}
pub fn run(mtm: MainThreadMarker, paths: &crate::entry::Paths, dir: &Path) -> std::io::Result<()> {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    app.finishLaunching();
    let fixture = paths.dir();
    let mut sample = paths.read_preview().map_err(std::io::Error::other)?;
    let cfg = aqb_services::effective_config(&sample["config"]);
    let mut board = history::Ledger {
        history: aqb_data::load_history(fixture)?,
        local: aqb_data::load_local(fixture, &cfg)?,
        ..Default::default()
    };
    board.update(&cfg);
    let snapshot = sample["snapshot"].take();
    let panel = crate::overview::Panel {
        spent: aqb_data::spending(fixture, &snapshot).unwrap_or_default(),
        ..Default::default()
    };
    let now = chrono::Local::now().timestamp();
    std::fs::create_dir_all(dir)?;
    for style in Style::ALL {
        for dark in [false, true] {
            let t = Theme::new(style, dark);
            let name = format!("{}-{}", style.key(), if dark { "dark" } else { "light" });
            grab(
                mtm,
                Pane::Quota,
                panel.scene(t, &cfg, &snapshot, now, 850.),
                dir,
                &format!("quota-{name}"),
            )?;
            for tab in 0..crate::settings::TABS.len() {
                let prefs = crate::settings::Settings {
                    tab,
                    isolated: true,
                    ..Default::default()
                };
                grab(
                    mtm,
                    Pane::Settings,
                    prefs.scene(t, &cfg, &snapshot, now),
                    dir,
                    &format!("settings-{tab}-{name}"),
                )?;
            }
            let (w, h) = history::SIZE;
            grab(
                mtm,
                Pane::History,
                board.scene(t, w, h),
                dir,
                &format!("history-{name}"),
            )?;
            for (offset, label) in [(1, "yesterday"), (2, "prior")] {
                board.selected =
                    Some(chrono::Local::now().date_naive() - chrono::Duration::days(offset));
                grab(
                    mtm,
                    Pane::History,
                    board.scene(t, w, h),
                    dir,
                    &format!("history-{label}-{name}"),
                )?;
            }
            board.detail = "codex".into();
            grab(
                mtm,
                Pane::Details,
                board.details(t),
                dir,
                &format!("info-codex-{name}"),
            )?;
            board.selected = None;
            if style == Style::Forest {
                for id in [
                    "catalog",
                    "claude",
                    "codex",
                    "opencode",
                    "doubao",
                    "workbuddy",
                    "trae",
                    "deepseek",
                ] {
                    let mut page = crate::accounts::Accounts::new(id);
                    grab(
                        mtm,
                        Pane::Accounts,
                        page.scene(t, &cfg, &snapshot),
                        dir,
                        &format!("accounts-{id}-{name}"),
                    )?;
                    if id != "catalog" {
                        page.handle(
                            &Action::Add,
                            &serde_json::json!({}),
                            &cfg,
                            &fixture.join("config.json"),
                        );
                        grab(
                            mtm,
                            Pane::Accounts,
                            page.scene(t, &cfg, &snapshot),
                            dir,
                            &format!("accounts-{id}-add-{name}"),
                        )?;
                    }
                }
                let (w, h) = history::MIN;
                grab(
                    mtm,
                    Pane::History,
                    board.scene(t, w, h),
                    dir,
                    &format!("history-small-{name}"),
                )?;
                for detail in ["workbuddy", ""] {
                    board.detail = detail.into();
                    grab(
                        mtm,
                        Pane::Details,
                        board.details(t),
                        dir,
                        &format!("info-{detail}-{name}"),
                    )?;
                }
            }
        }
    }
    Ok(())
}

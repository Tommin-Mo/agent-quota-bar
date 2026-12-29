#![deny(unsafe_op_in_unsafe_fn)]
mod accounts;
mod drawing;
mod entry;
mod history;
mod native;
mod native_slider;
mod overview;
mod qa;
mod runtime;
mod settings;
mod view;
pub const BUILD: &str = "83";
fn main() {
    // The launch environment sets allocator policy for this process only.
    std::env::remove_var("MallocSpaceEfficient");
    let mtm = objc2::MainThreadMarker::new().expect("macOS main thread");
    let rc = objc2::rc::autoreleasepool(|_| entry::run(mtm));
    std::process::exit(match rc {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            2
        }
    });
}

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask};
use wry::{WebView, WebViewExtMacOS};

/// Intercepts only local scroll events over this visible child view. Pass the
/// original event to the host (including trackpad phase and momentum), without
/// redelivering it through AppKit's event queue or affecting clicks.
pub(crate) struct ScrollMonitor(Retained<AnyObject>);

impl ScrollMonitor {
    pub fn install(view: &WebView) -> Option<Self> {
        let native = view.webview();
        let handler = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: AppKit provides a live event for the duration of its callback.
            let scroll = unsafe { event.as_ref() };
            if native.isHiddenOrHasHiddenAncestor()
                || !native
                    .window()
                    .is_some_and(|window| window.windowNumber() == scroll.windowNumber())
            {
                return event.as_ptr();
            }
            // SAFETY: This runs on the AppKit event thread and the child is retained.
            let Some(host) = (unsafe { native.superview() }) else {
                return event.as_ptr();
            };
            let location = host.convertPoint_fromView(scroll.locationInWindow(), None);
            if native.hitTest(location).is_some() {
                host.scrollWheel(scroll);
                std::ptr::null_mut()
            } else {
                event.as_ptr()
            }
        });
        // SAFETY: The callback returns the live input event or null, as AppKit expects.
        unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::ScrollWheel,
                &handler,
            )
        }
        .map(Self)
    }
}

impl Drop for ScrollMonitor {
    fn drop(&mut self) {
        // SAFETY: This token is exclusively owned and was returned by addLocalMonitor.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

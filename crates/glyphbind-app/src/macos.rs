//! macOS hands an app the files to open as Apple events, not on the command line: a double-click
//! in the Finder, Open With, a file dropped on the Dock icon, and glyphbind:// links. The window
//! library does not listen for them, so a double-clicked PDF started Glyphbind without the file.
//! Each file goes into the queue that other launches use on Windows and Linux (texsync.rs).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{define_class, msg_send, sel, AnyThread};
use objc2_foundation::{ns_string, NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter};

const fn code(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Opener does not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "GlyphbindOpener"]
    struct Opener;

    impl Opener {
        /// The app is about to start: from here on it answers "open these documents" and "open
        /// this address" itself. (Set earlier, the system's own handlers would replace these.)
        #[unsafe(method(ready:))]
        fn ready(&self, _: &NSNotification) {
            let manager = NSAppleEventManager::sharedAppleEventManager();
            for (class, id, handler) in [(b"aevt", b"odoc", sel!(open:reply:)), (b"GURL", b"GURL", sel!(link:reply:))] {
                // SAFETY: both methods take an event and a reply; this object is never freed.
                let _: () = unsafe { msg_send![&*manager, setEventHandler: self, andSelector: handler, forEventClass: code(class), andEventID: code(id)] };
            }
        }

        #[unsafe(method(open:reply:))]
        fn open(&self, event: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
            let Some(list) = direct_object(event) else { return };
            // A list of files, or one file by itself. (Lists count from 1.)
            let files: Vec<Retained<NSAppleEventDescriptor>> = match list.numberOfItems() {
                0 => vec![list],
                n => (1..=n).filter_map(|i| list.descriptorAtIndex(i)).collect(),
            };
            for path in files.iter().filter_map(|f| f.fileURLValue()).filter_map(|u| u.path()) {
                crate::texsync::enqueue(std::path::Path::new(&path.to_string()), 0);
            }
        }

        #[unsafe(method(link:reply:))]
        fn link(&self, event: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
            let link = direct_object(event).and_then(|d| d.stringValue()).map(|s| s.to_string()).unwrap_or_default();
            if let Some((pdf, page)) = glyphbind_core::review::parse_deep_link(&link) {
                crate::texsync::enqueue(&pdf, page.unwrap_or(1));
            }
        }
    }
);

fn direct_object(event: &NSAppleEventDescriptor) -> Option<Retained<NSAppleEventDescriptor>> {
    // SAFETY: paramDescriptorForKeyword: takes a four-letter code and returns a descriptor or nil.
    unsafe { msg_send![event, paramDescriptorForKeyword: code(b"----")] }
}

/// Call once before the window opens, on the main thread.
pub fn listen_for_files() {
    // SAFETY: a plain NSObject; `ready:` takes the notification.
    let opener: Retained<Opener> = unsafe { msg_send![Opener::alloc(), init] };
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(&opener, sel!(ready:), Some(ns_string!("NSApplicationWillFinishLaunchingNotification")), None);
    }
    // The notification centre does not keep its observers: this one stays as long as the app.
    std::mem::forget(opener);
}

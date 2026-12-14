//! The in-game phone: a real `WKWebView` over the game, not a texture.
//!
//! iOS will not run Chromium, and a snapshot of this view misses the video layer, so the page
//! stays a system web view. Rotating it changes only this view. The game window is left alone.
//! Touches outside the phone still go to the game; touches on it go to WebKit.

use super::{Point, Rect, Size, root_view};
use block2::RcBlock;
use objc2::{
    MainThreadMarker, MainThreadOnly, class, define_class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyObject, NSObject},
};
use objc2_foundation::NSString;
use std::cell::RefCell;

#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {}

const TOUCH_UP: isize = 1 << 6;
const EDIT_END: isize = 1 << 19;
const BUTTON_SYSTEM: isize = 1;
const HOME: &str = "https://www.google.com";

struct Phone {
    chrome: Retained<Chrome>,
    nav: Retained<Nav>,
    container: Retained<AnyObject>,
    web: Retained<AnyObject>,
    field: Retained<AnyObject>,
    buttons: Vec<Retained<AnyObject>>,
    landscape: bool,
    open: bool,
    started: bool,
    laid_out: Option<(i32, i32, i32, bool)>,
}

thread_local! {
    static PHONE: RefCell<Option<Phone>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `Chrome` implements no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HorizonPhoneChrome"]
    struct Chrome;

    impl Chrome {
        #[unsafe(method(phoneBack))]
        fn back(&self) {
            with_web(|web| {
                let can: bool = unsafe { msg_send![web, canGoBack] };
                if can {
                    let _: () = unsafe { msg_send![web, goBack] };
                }
            });
        }

        #[unsafe(method(phoneForward))]
        fn forward(&self) {
            with_web(|web| {
                let can: bool = unsafe { msg_send![web, canGoForward] };
                if can {
                    let _: () = unsafe { msg_send![web, goForward] };
                }
            });
        }

        #[unsafe(method(phoneReload))]
        fn reload(&self) {
            with_web(|web| {
                let _: () = unsafe { msg_send![web, reload] };
            });
        }

        #[unsafe(method(phoneHome))]
        fn home(&self) {
            with_web(|web| load(web, HOME));
        }

        #[unsafe(method(phoneRotate))]
        fn rotate(&self) {
            PHONE.with(|slot| {
                let mut slot = slot.borrow_mut();
                if let Some(phone) = slot.as_mut() {
                    phone.landscape = !phone.landscape;
                    phone.laid_out = None;
                }
            });
            layout_if_needed();
        }

        #[unsafe(method(phoneClose))]
        fn close_phone(&self) {
            close();
        }

        #[unsafe(method(phoneGo))]
        fn go(&self) {
            let text = PHONE.with(|slot| {
                slot.borrow().as_ref().and_then(|phone| field_text(&phone.field))
            });
            if let Some(url) = text.as_deref().and_then(crate::phone::browser_url) {
                with_web(|web| load(web, &url));
            }
        }
    }
);

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `Nav` implements no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HorizonPhoneNav"]
    struct Nav;

    impl Nav {
        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, web: &AnyObject, _navigation: Option<&AnyObject>) {
            if let Some(url) = page_url(web) {
                set_field(&url);
            }
        }
    }
);

fn with_web(f: impl FnOnce(&AnyObject)) {
    let web = PHONE.with(|slot| slot.borrow().as_ref().map(|phone| phone.web.clone()));
    if let Some(web) = web {
        f(&web);
    }
}

fn field_text(field: &AnyObject) -> Option<String> {
    // SAFETY: a live text field, on the main thread.
    let text: Option<Retained<NSString>> = unsafe { msg_send![field, text] };
    text.map(|text| text.to_string())
}

fn set_field(text: &str) {
    let shown = NSString::from_str(text);
    PHONE.with(|slot| {
        if let Some(phone) = slot.borrow().as_ref() {
            // SAFETY: a live text field, on the main thread.
            let _: () = unsafe { msg_send![&*phone.field, setText: &*shown] };
        }
    });
}

fn page_url(web: &AnyObject) -> Option<String> {
    // SAFETY: properties of a live web view, on the main thread.
    unsafe {
        let url: Option<Retained<AnyObject>> = msg_send![web, URL];
        let url = url?;
        let text: Option<Retained<NSString>> = msg_send![&*url, absoluteString];
        text.map(|text| text.to_string())
    }
}

fn load(web: &AnyObject, url: &str) {
    let Some(url) = crate::phone::browser_url(url) else {
        return;
    };
    let text = NSString::from_str(&url);
    // SAFETY: Foundation constructors and a live web view, on the main thread.
    unsafe {
        let nsurl: Option<Retained<AnyObject>> = msg_send![class!(NSURL), URLWithString: &*text];
        let Some(nsurl) = nsurl else {
            return;
        };
        let request: Option<Retained<AnyObject>> =
            msg_send![class!(NSURLRequest), requestWithURL: &*nsurl];
        let Some(request) = request else {
            return;
        };
        let _: () = msg_send![web, loadRequest: &*request];
    }
    set_field(&url);
}

fn color(red: f64, green: f64, blue: f64, alpha: f64) -> Option<Retained<AnyObject>> {
    // SAFETY: a UIKit class method.
    unsafe { msg_send![class!(UIColor), colorWithRed: red, green: green, blue: blue, alpha: alpha] }
}

fn suspend(web: &AnyObject, paused: bool) {
    let done = RcBlock::new(|| {});
    // SAFETY: iOS 15 method; this app's minimum is iOS 16. UIKit copies the handler.
    let _: () = unsafe {
        msg_send![web, setAllMediaPlaybackSuspended: paused, completionHandler: &*done]
    };
}

fn playback(on: bool) {
    // SAFETY: the shared session, as `audio_session` sets it. Playback so a video is not silent
    // under the silent switch; Ambient again when the phone closes, which is what the game uses.
    unsafe {
        let session: Option<Retained<AnyObject>> =
            msg_send![class!(AVAudioSession), sharedInstance];
        let Some(session) = session else {
            return;
        };
        let name = if on {
            "AVAudioSessionCategoryPlayback"
        } else {
            "AVAudioSessionCategoryAmbient"
        };
        let category = NSString::from_str(name);
        // MixWithOthers is 1. Ambient takes no options.
        let options: usize = if on { 1 } else { 0 };
        let _: bool = msg_send![
            &*session,
            setCategory: &*category,
            withOptions: options,
            error: std::ptr::null_mut::<*mut AnyObject>()
        ];
        let _: bool = msg_send![&*session, setActive: true, error: std::ptr::null_mut::<*mut AnyObject>()];
    }
}

fn button(title: &str, action: objc2::runtime::Sel) -> Option<Retained<AnyObject>> {
    let chrome = PHONE.with(|slot| slot.borrow().as_ref().map(|phone| phone.chrome.clone()));
    let chrome = chrome?;
    let label = NSString::from_str(title);
    // SAFETY: main-thread UIKit, live objects.
    unsafe {
        let button: Option<Retained<AnyObject>> =
            msg_send![class!(UIButton), buttonWithType: BUTTON_SYSTEM];
        let button = button?;
        let _: () = msg_send![&*button, setTitle: &*label, forState: 0isize];
        if let Some(white) = color(1.0, 1.0, 1.0, 1.0) {
            let _: () = msg_send![&*button, setTitleColor: &*white, forState: 0isize];
        }
        let _: () = msg_send![&*button, addTarget: &*chrome, action: action, forControlEvents: TOUCH_UP];
        Some(button)
    }
}

fn build(mtm: MainThreadMarker) -> bool {
    if PHONE.with(|slot| slot.borrow().is_some()) {
        return true;
    }
    let Some(root) = root_view() else {
        return false;
    };
    let chrome: Retained<Chrome> = unsafe { msg_send![Chrome::alloc(mtm), init] };
    let nav: Retained<Nav> = unsafe { msg_send![Nav::alloc(mtm), init] };
    // SAFETY: WebKit and UIKit constructors, on the main thread. A nil result stops the build.
    // The closure returns Option, so `?` stays here instead of leaving `build`.
    let built = (|| unsafe {
        let config: Option<Retained<AnyObject>> = msg_send![class!(WKWebViewConfiguration), new];
        let config = config?;
        let _: () = msg_send![&*config, setAllowsInlineMediaPlayback: true];
        let _: () = msg_send![&*config, setMediaTypesRequiringUserActionForPlayback: 0usize];
        let zero = Rect {
            origin: Point { x: 0.0, y: 0.0 },
            size: Size { width: 1.0, height: 1.0 },
        };
        let web_alloc: Allocated<AnyObject> = msg_send![class!(WKWebView), alloc];
        let web: Option<Retained<AnyObject>> =
            msg_send![web_alloc, initWithFrame: zero, configuration: &*config];
        let web = web?;
        let _: () = msg_send![&*web, setNavigationDelegate: &*nav];
        let _: () = msg_send![&*web, setAllowsBackForwardNavigationGestures: true];
        let agent = NSString::from_str(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
        );
        let _: () = msg_send![&*web, setCustomUserAgent: &*agent];
        if let Some(page) = color(1.0, 1.0, 1.0, 1.0) {
            let _: () = msg_send![&*web, setBackgroundColor: &*page];
        }
        let field_alloc: Allocated<AnyObject> = msg_send![class!(UITextField), alloc];
        let field: Option<Retained<AnyObject>> = msg_send![field_alloc, initWithFrame: zero];
        let field = field?;
        let placeholder = NSString::from_str("google.com");
        let _: () = msg_send![&*field, setPlaceholder: &*placeholder];
        let _: () = msg_send![&*field, setAutocapitalizationType: 0isize];
        let _: () = msg_send![&*field, setAutocorrectionType: 1isize];
        let _: () = msg_send![&*field, setSpellCheckingType: 1isize];
        let _: () = msg_send![&*field, setKeyboardType: 3isize];
        let _: () = msg_send![&*field, setReturnKeyType: 1isize];
        let _: () = msg_send![&*field, setClearButtonMode: 1isize];
        if let Some(ink) = color(1.0, 1.0, 1.0, 1.0) {
            let _: () = msg_send![&*field, setTextColor: &*ink];
        }
        if let Some(paper) = color(0.16, 0.16, 0.18, 1.0) {
            let _: () = msg_send![&*field, setBackgroundColor: &*paper];
        }
        let container_alloc: Allocated<AnyObject> = msg_send![class!(UIView), alloc];
        let container: Option<Retained<AnyObject>> = msg_send![container_alloc, initWithFrame: zero];
        let container = container?;
        if let Some(bezel) = color(0.07, 0.07, 0.08, 0.96) {
            let _: () = msg_send![&*container, setBackgroundColor: &*bezel];
        }
        let _: () = msg_send![&*container, setClipsToBounds: true];
        let layer: Option<Retained<AnyObject>> = msg_send![&*container, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setCornerRadius: 22.0f64];
        }
        let _: () = msg_send![&*container, setHidden: true];
        let _: () = msg_send![&*container, setUserInteractionEnabled: false];
        let _: () = msg_send![&*container, addSubview: &*field];
        let _: () = msg_send![&*container, addSubview: &*web];
        let _: () = msg_send![&*root, addSubview: &*container];
        let _: () = msg_send![&*field, addTarget: &*chrome, action: objc2::sel!(phoneGo), forControlEvents: EDIT_END];
        Some((container, web, field))
    })();
    let Some((container, web, field)) = built else {
        return false;
    };
    PHONE.with(|slot| {
        *slot.borrow_mut() = Some(Phone {
            chrome,
            nav,
            container,
            web,
            field,
            buttons: Vec::new(),
            landscape: false,
            open: false,
            started: false,
            laid_out: None,
        });
    });
    let titles: [(&str, objc2::runtime::Sel); 6] = [
        ("‹", objc2::sel!(phoneBack)),
        ("›", objc2::sel!(phoneForward)),
        ("⟳", objc2::sel!(phoneReload)),
        ("⌂", objc2::sel!(phoneHome)),
        ("⇄", objc2::sel!(phoneRotate)),
        ("✕", objc2::sel!(phoneClose)),
    ];
    let mut buttons = Vec::new();
    for (title, action) in titles {
        let Some(made) = button(title, action) else {
            PHONE.with(|slot| *slot.borrow_mut() = None);
            return false;
        };
        PHONE.with(|slot| {
            if let Some(phone) = slot.borrow().as_ref() {
                // SAFETY: both views are live, on the main thread.
                let _: () = unsafe { msg_send![&*phone.container, addSubview: &*made] };
            }
        });
        buttons.push(made);
    }
    let stored = PHONE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(phone) = guard.as_mut() else {
            return false;
        };
        phone.buttons = buttons;
        true
    });
    if !stored {
        PHONE.with(|slot| *slot.borrow_mut() = None);
    }
    stored
}

fn bounds_of(view: &AnyObject) -> Rect {
    // SAFETY: a live view, on the main thread. A zero rect is the failure value.
    unsafe { msg_send![view, bounds] }
}

fn place(view: &AnyObject, frame: Rect) {
    // SAFETY: a live view, on the main thread.
    let _: () = unsafe { msg_send![view, setFrame: frame] };
}

fn layout_if_needed() {
    let Some(root) = root_view() else {
        return;
    };
    let bounds = bounds_of(&root);
    let keyboard = f64::from(crate::keyboard_height());
    let key = (
        (bounds.size.width * 10.0) as i32,
        (bounds.size.height * 10.0) as i32,
        (keyboard * 10.0) as i32,
    );
    let landscape = PHONE.with(|slot| slot.borrow().as_ref().is_some_and(|phone| phone.landscape));
    let stamp = (key.0, key.1, key.2, landscape);
    let same = PHONE.with(|slot| slot.borrow().as_ref().is_some_and(|phone| phone.laid_out == Some(stamp)));
    if same {
        return;
    }
    let usable_h = (bounds.size.height - keyboard).max(120.0);
    let limit = (bounds.size.width - 16.0).max(120.0);
    let (width, height) = if landscape {
        let width = (bounds.size.width * 0.72).min(usable_h * 1.8).min(limit).max(160.0);
        let height = (width * 0.62).min(usable_h - 8.0).max(120.0);
        (width.min(limit), height)
    } else {
        let height = (usable_h * 0.88).min(bounds.size.width * 2.05).max(220.0);
        let width = (height * 0.5).min(bounds.size.width * 0.48).min(limit).max(148.0);
        (width.min(limit), height.min(usable_h - 8.0))
    };
    let frame = Rect {
        origin: Point {
            x: 10.0,
            y: ((usable_h - height) * 0.28).max(8.0),
        },
        size: Size { width, height },
    };
    let button_row = 34.0;
    let field_row = 32.0;
    let pad = 6.0;
    PHONE.with(|slot| {
        let guard = slot.borrow();
        let Some(phone) = guard.as_ref() else {
            return;
        };
        place(&phone.container, frame);
        let count = phone.buttons.len().max(1) as f64;
        let button_w = (width - pad * 2.0) / count;
        for (index, button) in phone.buttons.iter().enumerate() {
            place(
                button,
                Rect {
                    origin: Point {
                        x: pad + button_w * index as f64,
                        y: pad,
                    },
                    size: Size {
                        width: button_w - 2.0,
                        height: button_row,
                    },
                },
            );
        }
        place(
            &phone.field,
            Rect {
                origin: Point {
                    x: pad,
                    y: pad + button_row,
                },
                size: Size {
                    width: width - pad * 2.0,
                    height: field_row - 4.0,
                },
            },
        );
        let web_y = pad + button_row + field_row;
        place(
            &phone.web,
            Rect {
                origin: Point { x: pad, y: web_y },
                size: Size {
                    width: width - pad * 2.0,
                    height: (height - web_y - pad).max(40.0),
                },
            },
        );
    });
    PHONE.with(|slot| {
        if let Some(phone) = slot.borrow_mut().as_mut() {
            phone.laid_out = Some(stamp);
        }
    });
}

fn show(open: bool) {
    PHONE.with(|slot| {
        let guard = slot.borrow();
        let Some(phone) = guard.as_ref() else {
            return;
        };
        // SAFETY: a live view, on the main thread.
        unsafe {
            let _: () = msg_send![&*phone.container, setHidden: !open];
            let _: () = msg_send![&*phone.container, setUserInteractionEnabled: open];
        }
        suspend(&phone.web, !open);
    });
    playback(open);
}

/// Flip the phone. False when it could not be built (no window yet, or not the main thread).
pub fn toggle() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    if !build(mtm) {
        return false;
    }
    let next = PHONE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let phone = slot.as_mut()?;
        phone.open = !phone.open;
        let first = phone.open && !phone.started;
        if first {
            phone.started = true;
        }
        Some((phone.open, first))
    });
    let Some((open, first)) = next else {
        return false;
    };
    if open {
        layout_if_needed();
        keep_front();
        if first {
            with_web(|web| load(web, HOME));
        }
    }
    show(open);
    true
}

/// Hide the phone and stop its media. The page is kept for the next open.
pub fn close() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let was = PHONE.with(|slot| {
        slot.borrow_mut().as_mut().is_some_and(|phone| {
            let was = phone.open;
            phone.open = false;
            was
        })
    });
    if was {
        show(false);
    }
}

/// Keep the phone above the game view while it is open.
pub fn keep_front() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let open = PHONE.with(|slot| slot.borrow().as_ref().is_some_and(|phone| phone.open));
    if !open {
        return;
    }
    layout_if_needed();
    let Some(root) = root_view() else {
        return;
    };
    PHONE.with(|slot| {
        if let Some(phone) = slot.borrow().as_ref() {
            // SAFETY: both views are live, on the main thread.
            let _: () = unsafe { msg_send![&*root, bringSubviewToFront: &*phone.container] };
        }
    });
}

/// The app left the screen. An open page stays, and its media stops.
pub fn background() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let open = PHONE.with(|slot| slot.borrow().as_ref().is_some_and(|phone| phone.open));
    if !open {
        return;
    }
    with_web(|web| suspend(web, true));
    playback(false);
}

/// The app is on screen again. An open page plays again.
pub fn foreground() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let open = PHONE.with(|slot| slot.borrow().as_ref().is_some_and(|phone| phone.open));
    if !open {
        return;
    }
    playback(true);
    with_web(|web| suspend(web, false));
    keep_front();
}

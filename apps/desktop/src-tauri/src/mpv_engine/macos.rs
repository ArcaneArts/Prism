use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle, Thread};
use std::time::Duration;

use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::{AnyThread, MainThreadMarker, rc::Retained};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSImage, NSImageScaling, NSImageView, NSView, NSWindowOrderingMode,
};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace,
    CGImage, CGImageAlphaInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::NSSize;

use super::{MpvEvent, MpvHandle, load_sym};

pub(super) const MPV_EVENT_VIDEO_RECONFIG: c_int = 17;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;
const MPV_RENDER_UPDATE_FRAME: u64 = 1;

struct Host(Retained<NSImageView>);

impl Host {
    fn attach(window: &tauri::WebviewWindow) -> Result<MainThreadBound<Self>, String> {
        let (sender, receiver) = mpsc::channel();
        window
            .with_webview(move |platform| {
                let host = MainThreadMarker::new().and_then(|marker| unsafe {
                    let webview = platform.inner().cast::<NSView>().as_ref()?;
                    let parent = webview.superview()?;
                    let image = NSImageView::initWithFrame(marker.alloc(), webview.frame());
                    image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                    image.setAutoresizingMask(
                        NSAutoresizingMaskOptions::ViewWidthSizable
                            | NSAutoresizingMaskOptions::ViewHeightSizable,
                    );
                    parent.addSubview_positioned_relativeTo(
                        &image,
                        NSWindowOrderingMode::Below,
                        Some(webview),
                    );
                    Some(MainThreadBound::new(Self(image), marker))
                });
                let _ = sender.send(host);
            })
            .map_err(|err| err.to_string())?;
        receiver
            .recv_timeout(Duration::from_secs(5))
            .map_err(|err| format!("Could not open the video surface: {err}"))?
            .ok_or_else(|| "Could not attach the video surface behind the WebView.".into())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.0.removeFromSuperview();
    }
}

struct Frames {
    host: MainThreadBound<Host>,
    pending: Mutex<Option<CFRetained<CGImage>>>,
}

impl Frames {
    fn present(self: &Arc<Self>, frame: CFRetained<CGImage>) {
        if self.pending.lock().unwrap().replace(frame).is_some() {
            return;
        }
        let frames = Arc::downgrade(self);
        DispatchQueue::main().exec_async(move || {
            let Some(frames) = frames.upgrade() else {
                return;
            };
            let frame = frames.pending.lock().unwrap().take().unwrap();
            let marker = MainThreadMarker::new().unwrap();
            let image = NSImage::initWithCGImage_size(NSImage::alloc(), &frame, NSSize::ZERO);
            frames.host.get(marker).0.setImage(Some(&image));
        });
    }
}

pub(super) struct Picture {
    size: Arc<Mutex<[c_int; 2]>>,
    thread: Thread,
}

impl Picture {
    pub(super) fn resize(&self, handle: &MpvHandle) {
        let (Some(width), Some(height)) = (
            handle.get_prop_i64("dwidth"),
            handle.get_prop_i64("dheight"),
        ) else {
            return;
        };
        if width > 0 && height > 0 {
            let scale = (3840.0 / width.max(height) as f64).min(1.0);
            *self.size.lock().unwrap() =
                [width, height].map(|side| (side as f64 * scale).round().max(1.0) as c_int);
            self.thread.unpark();
        }
    }
}

pub(super) struct Renderer {
    _frames: Arc<Frames>,
    size: Arc<Mutex<[c_int; 2]>>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Renderer {
    pub(super) fn start(
        window: &tauri::WebviewWindow,
        handle: Arc<MpvHandle>,
        callback: Arc<dyn Fn(MpvEvent) + Send + Sync>,
    ) -> Result<Self, String> {
        let frames = Arc::new(Frames {
            host: Host::attach(window)?,
            pending: Mutex::new(None),
        });
        let size = Arc::new(Mutex::new([640, 360]));
        let stopping = Arc::new(AtomicBool::new(false));
        let output = frames.clone();
        let dimensions = size.clone();
        let stop = stopping.clone();
        let (ready, opened) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("prism-mpv-render".into())
            .spawn(move || {
                let context = match Context::open(&handle) {
                    Ok(context) => context,
                    Err(message) => {
                        let _ = ready.send(Err(message));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                let mut last_size = [0, 0];
                while !stop.load(Ordering::Acquire) {
                    let size = *dimensions.lock().unwrap();
                    let flags = unsafe { (context.update)(context.raw) };
                    if flags & MPV_RENDER_UPDATE_FRAME != 0 || size != last_size {
                        match context.draw(&handle, size) {
                            Ok(frame) => output.present(frame),
                            Err(message) => {
                                callback(MpvEvent::PlaybackError { message });
                                break;
                            }
                        }
                        last_size = size;
                    }
                    thread::park();
                }
            })
            .map_err(|err| err.to_string())?;
        let renderer = Self {
            _frames: frames,
            size,
            stopping,
            worker: Some(worker),
        };
        opened.recv().map_err(|err| err.to_string())??;
        Ok(renderer)
    }

    pub(super) fn picture(&self) -> Picture {
        Picture {
            size: self.size.clone(),
            thread: self.worker.as_ref().unwrap().thread().clone(),
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

#[repr(C)]
struct Param(c_int, *mut c_void);

struct Context {
    raw: *mut c_void,
    space: CFRetained<CGColorSpace>,
    thread: Box<Thread>,
    update: unsafe extern "C" fn(*mut c_void) -> u64,
    render: unsafe extern "C" fn(*mut c_void, *mut Param) -> c_int,
    set_callback:
        unsafe extern "C" fn(*mut c_void, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void),
    free: unsafe extern "C" fn(*mut c_void),
}

unsafe extern "C" fn wake(data: *mut c_void) {
    unsafe { &*data.cast::<Thread>() }.unpark();
}

impl Context {
    fn open(handle: &MpvHandle) -> Result<Self, String> {
        let library = &handle._library;
        let create: unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut Param) -> c_int =
            unsafe { load_sym(library, b"mpv_render_context_create\0")? };
        let mut context = unsafe {
            Self {
                raw: ptr::null_mut(),
                space: CGColorSpace::with_name(Some(kCGColorSpaceSRGB))
                    .ok_or("Cannot create the video color space.")?,
                thread: Box::new(thread::current()),
                update: load_sym(library, b"mpv_render_context_update\0")?,
                render: load_sym(library, b"mpv_render_context_render\0")?,
                set_callback: load_sym(library, b"mpv_render_context_set_update_callback\0")?,
                free: load_sym(library, b"mpv_render_context_free\0")?,
            }
        };
        let mut params = [
            Param(MPV_RENDER_PARAM_API_TYPE, c"sw".as_ptr().cast_mut().cast()),
            Param(0, ptr::null_mut()),
        ];
        let result = unsafe { create(&mut context.raw, handle.ctx, params.as_mut_ptr()) };
        if result < 0 {
            return Err(handle.err_msg(result, "mpv_render_context_create"));
        }
        unsafe {
            (context.set_callback)(
                context.raw,
                Some(wake),
                ptr::from_mut(&mut *context.thread).cast(),
            )
        };
        Ok(context)
    }

    fn draw(
        &self,
        handle: &MpvHandle,
        mut size: [c_int; 2],
    ) -> Result<CFRetained<CGImage>, String> {
        let [width, height] = size.map(|side| side as usize);
        let mut stride = (4 * width).next_multiple_of(64);
        let bitmap = unsafe {
            CGBitmapContextCreate(
                ptr::null_mut(),
                width,
                height,
                8,
                stride,
                Some(&self.space),
                CGImageAlphaInfo::NoneSkipLast.0,
            )
        }
        .ok_or("Cannot allocate a video frame.")?;
        let pixels = CGBitmapContextGetData(Some(&bitmap));
        if pixels.is_null() {
            return Err("Cannot access the video frame.".into());
        }
        let mut params = [
            Param(MPV_RENDER_PARAM_SW_SIZE, size.as_mut_ptr().cast()),
            Param(
                MPV_RENDER_PARAM_SW_FORMAT,
                c"rgb0".as_ptr().cast_mut().cast(),
            ),
            Param(
                MPV_RENDER_PARAM_SW_STRIDE,
                ptr::from_mut(&mut stride).cast(),
            ),
            Param(MPV_RENDER_PARAM_SW_POINTER, pixels),
            Param(0, ptr::null_mut()),
        ];
        let result = unsafe { (self.render)(self.raw, params.as_mut_ptr()) };
        if result < 0 {
            return Err(handle.err_msg(result, "mpv_render_context_render"));
        }
        CGBitmapContextCreateImage(Some(&bitmap))
            .ok_or_else(|| "Cannot display the video frame.".into())
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                (self.set_callback)(self.raw, None, ptr::null_mut());
                (self.free)(self.raw);
            }
        }
    }
}

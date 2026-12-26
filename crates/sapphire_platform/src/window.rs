//! The OS window and the native handles a renderer draws into.

use std::ffi::{c_int, c_ulong, c_void};
use std::num::NonZeroIsize;
use std::ptr::{self, NonNull};
use std::rc::Rc;

use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, AppKitDisplayHandle, AppKitWindowHandle, HandleError,
    RawDisplayHandle, RawWindowHandle, UiKitDisplayHandle, UiKitWindowHandle, WaylandDisplayHandle,
    WaylandWindowHandle, Win32WindowHandle, WindowsDisplayHandle, XlibDisplayHandle, XlibWindowHandle,
};
use sdl3_sys::init::{SDL_INIT_VIDEO, SDL_WasInit};
use sdl3_sys::keyboard::{
    SDL_CAPITALIZE_NONE, SDL_CAPITALIZE_SENTENCES, SDL_PROP_TEXTINPUT_AUTOCORRECT_BOOLEAN,
    SDL_PROP_TEXTINPUT_CAPITALIZATION_NUMBER, SDL_PROP_TEXTINPUT_TYPE_NUMBER, SDL_SetTextInputArea,
    SDL_StartTextInput, SDL_StartTextInputWithProperties, SDL_StopTextInput, SDL_TEXTINPUT_TYPE_TEXT,
    SDL_TextInputActive,
};
use sdl3_sys::metal::{SDL_Metal_CreateView, SDL_Metal_DestroyView, SDL_Metal_GetLayer};
use sdl3_sys::mouse::SDL_SetWindowRelativeMouseMode;
use sdl3_sys::properties::{
    SDL_CreateProperties, SDL_DestroyProperties, SDL_GetNumberProperty, SDL_GetPointerProperty,
    SDL_PropertiesID, SDL_SetBooleanProperty, SDL_SetNumberProperty,
};
use sdl3_sys::rect::SDL_Rect;
use sdl3_sys::video::{
    SDL_CreateWindow, SDL_DestroyWindow, SDL_GetWindowDisplayScale, SDL_GetWindowFlags, SDL_GetWindowID,
    SDL_GetWindowPixelDensity, SDL_GetWindowProperties, SDL_GetWindowSafeArea, SDL_GetWindowSize,
    SDL_GetWindowSizeInPixels, SDL_GetWindowTitle, SDL_PROP_WINDOW_WAYLAND_DISPLAY_POINTER,
    SDL_PROP_WINDOW_WAYLAND_SURFACE_POINTER, SDL_PROP_WINDOW_WIN32_HWND_POINTER,
    SDL_PROP_WINDOW_WIN32_INSTANCE_POINTER, SDL_PROP_WINDOW_X11_DISPLAY_POINTER,
    SDL_PROP_WINDOW_X11_SCREEN_NUMBER, SDL_PROP_WINDOW_X11_WINDOW_NUMBER, SDL_SetWindowTitle,
    SDL_WINDOW_FULLSCREEN, SDL_WINDOW_HIGH_PIXEL_DENSITY, SDL_WINDOW_INPUT_FOCUS, SDL_WINDOW_METAL,
    SDL_WINDOW_MINIMIZED, SDL_WINDOW_RESIZABLE, SDL_Window, SDL_WindowFlags,
};

use crate::app::RunId;
use crate::system::Os;
use crate::{LOG_TARGET, PlatformError, sdl};

/// Identifies a window in [`Event::Window`](crate::Event::Window) and input events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(pub(crate) u32);

impl WindowId {
    /// An id for synthetic events (tests, input replays). Real ids come from SDL and
    /// [`Window::id`].
    pub const fn from_raw(id: u32) -> Self {
        Self(id)
    }
}

/// A size in pixels or window coordinates, depending on where it comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// An axis-aligned rectangle in window coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// What a text field takes, which sets up the on-screen keyboard
/// ([`Window::start_text_input`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextInputKind {
    /// Exactly what is typed, with no automatic capitals or corrections: commands, identifiers,
    /// codes.
    #[default]
    Verbatim,
    /// Sentences, capitalized and autocorrected as the platform does for messages.
    Prose,
}

/// How to create the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDesc {
    pub title: String,
    /// Initial size in window coordinates (the units of [`Window::size`]). Ignored on
    /// mobile.
    pub size: Size,
    /// Whether the user can resize the window. Ignored on mobile.
    pub resizable: bool,
    /// Borderless fullscreen on the window's display. Always on for mobile.
    pub fullscreen: bool,
}

impl Default for WindowDesc {
    fn default() -> Self {
        Self {
            title: String::from("Sapphire"),
            size: Size { width: 1280, height: 720 },
            resizable: true,
            fullscreen: false,
        }
    }
}

/// An OS window (M0 uses exactly one).
///
/// Created by [`Platform::create_window`](crate::Platform::create_window). Like
/// [`Platform`](crate::Platform) it stays on the main thread. The renderer draws into
/// it through a [`SurfaceHandle`] from [`surface_handle`](Self::surface_handle). The
/// native window is destroyed when the `Window` and every `SurfaceHandle` taken from it
/// have been dropped, or with SDL when the app's run ends, whichever comes first.
///
/// A window kept past the end of its run (in a thread-local, say) is gone: it reports zero sizes
/// and scales, gives no surface handle, and ignores text input, also in a later run.
#[derive(Debug)]
pub struct Window {
    inner: Rc<WindowInner>,
}

/// The SDL window and the objects created with it, shared by the [`Window`] and its
/// [`SurfaceHandle`]s so the native window outlives every GPU surface built on it.
#[derive(Debug)]
struct WindowInner {
    raw: NonNull<SDL_Window>,
    id: WindowId,
    /// The SDL Metal view (an `NSView` / `UIView`) on Apple targets.
    metal_view: Option<NonNull<c_void>>,
    metal_layer: Option<NonNull<c_void>>,
    /// The app run the window was made in; SDL destroys it when that run ends (review PA-005).
    run: RunId,
}

impl Window {
    /// Creates the window. Only called through `Platform`, which guarantees SDL video
    /// is initialized and that we are on the main thread.
    pub(crate) fn create(desc: &WindowDesc) -> Result<Self, PlatformError> {
        let mobile = cfg!(any(target_os = "ios", target_os = "android"));
        let apple = cfg!(target_vendor = "apple");

        let mut flags = SDL_WINDOW_HIGH_PIXEL_DENSITY;
        if desc.resizable {
            flags |= SDL_WINDOW_RESIZABLE;
        }
        if desc.fullscreen || mobile {
            flags |= SDL_WINDOW_FULLSCREEN;
        }
        if apple {
            flags |= SDL_WINDOW_METAL;
        }
        let title = sdl::c_string_lossy(&desc.title);
        let width = c_int::try_from(desc.size.width).unwrap_or(c_int::MAX);
        let height = c_int::try_from(desc.size.height).unwrap_or(c_int::MAX);

        // SAFETY: SDL video is initialized and this is the main thread (see above); the
        // title is a valid C string that SDL copies.
        let raw = unsafe { SDL_CreateWindow(title.as_ptr(), width, height, flags) };
        let raw = NonNull::new(raw).ok_or_else(|| sdl::error("SDL_CreateWindow"))?;
        // SAFETY: `raw` is the live window just created.
        let id = WindowId(unsafe { SDL_GetWindowID(raw.as_ptr()) }.0);
        // From here on, `Drop` cleans up if a later step fails.
        let mut inner = WindowInner { raw, id, metal_view: None, metal_layer: None, run: RunId::current() };
        // SDL's own display link for the window would hold a ProMotion panel at 120 Hz.
        #[cfg(target_os = "ios")]
        crate::ios_loop::stop_window_link(raw);

        if apple {
            // SAFETY: the window was created with SDL_WINDOW_METAL.
            let view = unsafe { SDL_Metal_CreateView(raw.as_ptr()) };
            let view = NonNull::new(view).ok_or_else(|| sdl::error("SDL_Metal_CreateView"))?;
            inner.metal_view = Some(view);
            // SAFETY: `view` is the live Metal view created above.
            let layer = unsafe { SDL_Metal_GetLayer(view.as_ptr()) };
            inner.metal_layer = Some(NonNull::new(layer).ok_or_else(|| sdl::error("SDL_Metal_GetLayer"))?);
        }
        Ok(Self { inner: Rc::new(inner) })
    }

    /// The SDL window, while it exists: `None` once the run it was made in has ended, when SDL
    /// destroyed it.
    fn raw(&self) -> Option<*mut SDL_Window> {
        self.inner.is_live().then(|| self.inner.raw.as_ptr())
    }

    pub fn id(&self) -> WindowId {
        self.inner.id
    }

    /// Names the window where the OS shows it: its title bar, task switcher and dock. A game names it in
    /// the player's language once its strings load, and again when the language changes; mobile shows
    /// no title.
    pub fn set_title(&self, title: &str) {
        let Some(raw) = self.raw() else { return };
        let title = sdl::c_string_lossy(title);
        // SAFETY: the window is live, this is the main thread, and the title is a valid C string that
        // SDL copies.
        if !unsafe { SDL_SetWindowTitle(raw, title.as_ptr()) } {
            tracing::warn!(target: LOG_TARGET, error = %sdl::last_error(), "SDL_SetWindowTitle failed");
        }
    }

    /// The window's title, as last set; empty once the window is gone.
    pub fn title(&self) -> String {
        let Some(raw) = self.raw() else { return String::new() };
        // SAFETY: the window is live; SDL's string stays valid until the title next changes, and is
        // copied before any other SDL call.
        unsafe { sdl::borrowed_string(SDL_GetWindowTitle(raw)) }.unwrap_or_default()
    }

    /// The size in window coordinates (the space mouse positions and
    /// [`safe_area`](Self::safe_area) use).
    pub fn size(&self) -> Size {
        let Some(raw) = self.raw() else { return Size::default() };
        let (mut w, mut h) = (0, 0);
        // SAFETY: the window is live and the out-pointers are valid; on failure SDL
        // leaves them at zero.
        unsafe { SDL_GetWindowSize(raw, &mut w, &mut h) };
        to_size(w, h)
    }

    /// Whether the keyboard's focus is here, as SDL last heard it; `false` once the window is gone.
    pub fn has_keyboard_focus(&self) -> bool {
        // SAFETY: the window is live.
        self.raw().is_some_and(|raw| (unsafe { SDL_GetWindowFlags(raw) } & SDL_WINDOW_INPUT_FOCUS).0 != 0)
    }

    /// Asks for the pointer, or gives it back. While this is on and the window has the keyboard's
    /// focus the cursor hides and holds still, and [`Event::MouseMotion`](crate::Event::MouseMotion)'s
    /// `dx` and `dy` go on past the screen's edges, in the units they always had.
    ///
    /// It's a setting of the window, and SDL acts on it by focus: losing focus lets the pointer go
    /// at once, and coming back takes it again if the setting is still on. Turning it off puts the
    /// cursor back where the last position said. SDL ends it when it quits.
    pub fn set_relative_mouse(&self, on: bool) {
        let Some(raw) = self.raw() else { return };
        // SAFETY: the window is live and this is the main thread.
        if !unsafe { SDL_SetWindowRelativeMouseMode(raw, on) } {
            tracing::warn!(
                target: LOG_TARGET,
                on,
                error = %sdl::last_error(),
                "SDL_SetWindowRelativeMouseMode failed"
            );
        }
    }

    /// The drawable size in pixels: the size to configure the swapchain with.
    pub fn pixel_size(&self) -> Size {
        let Some(raw) = self.raw() else { return Size::default() };
        let (mut w, mut h) = (0, 0);
        // SAFETY: as in `size`.
        unsafe { SDL_GetWindowSizeInPixels(raw, &mut w, &mut h) };
        to_size(w, h)
    }

    /// The size to keep the swapchain at: [`Self::pixel_size`], or 0×0 while a desktop's window is minimized. SDL
    /// goes on giving that one a size, and tells of a change to it, as when its display's scale changes, but nobody
    /// sees its frames. Its [`Restored`](crate::WindowEvent::Restored) comes once it's back.
    pub fn surface_size(&self) -> Size {
        let Some(raw) = self.raw() else { return Size::default() };
        // SAFETY: the window is live.
        let flags = unsafe { SDL_GetWindowFlags(raw) };
        surface_size(self.pixel_size(), flags, Os::CURRENT)
    }

    /// Pixels per window coordinate (2.0 on a Retina display); 0 once the window is gone, as SDL
    /// reports a failure.
    pub fn pixel_density(&self) -> f32 {
        // SAFETY: the window is live.
        self.raw().map_or(0.0, |raw| unsafe { SDL_GetWindowPixelDensity(raw) })
    }

    /// The scale UI should be drawn at, combining pixel density with the user's display
    /// scaling setting (for example 1.5 on a 150% Windows display); 0 once the window is gone.
    pub fn display_scale(&self) -> f32 {
        // SAFETY: the window is live.
        self.raw().map_or(0.0, |raw| unsafe { SDL_GetWindowDisplayScale(raw) })
    }

    /// Points per window coordinate ([`points_per_coordinate`]): what turns a distance on this window
    /// into one the same size on any screen. 1 once the window is gone.
    pub fn points_per_coordinate(&self) -> f32 {
        points_per_coordinate(self.pixel_density(), self.display_scale())
    }

    /// The part of the window, in window coordinates, not covered by notches, rounded
    /// corners or system bars. Equals the whole window on desktop. Re-query after
    /// [`WindowEvent::SafeAreaChanged`](crate::WindowEvent::SafeAreaChanged).
    pub fn safe_area(&self) -> Rect {
        let Some(raw) = self.raw() else { return Rect::default() };
        let mut rect = SDL_Rect::default();
        // SAFETY: the window is live and `rect` is a valid out-pointer.
        let ok = unsafe { SDL_GetWindowSafeArea(raw, &mut rect) };
        if !ok {
            let Size { width, height } = self.size();
            return Rect { x: 0, y: 0, width, height };
        }
        let Size { width, height } = to_size(rect.w, rect.h);
        Rect { x: rect.x, y: rect.y, width, height }
    }

    /// Takes hold of the native objects a GPU surface for this window is created from.
    /// See [`SurfaceHandle`] for how long to keep it.
    ///
    /// # Errors
    ///
    /// - [`HandleError::Unavailable`] on Android while the app is in the background,
    ///   when the window has no `ANativeWindow`. Try again after
    ///   [`LifecycleEvent::DidEnterForeground`](crate::LifecycleEvent::DidEnterForeground).
    ///   Also once the run the window was made in has ended.
    /// - [`HandleError::NotSupported`] under SDL video drivers that have no
    ///   raw-window-handle equivalent (offscreen, KMSDRM).
    pub fn surface_handle(&self) -> Result<SurfaceHandle, HandleError> {
        let raw = self.raw().ok_or(HandleError::Unavailable)?;
        // SAFETY: the window is live.
        let props = unsafe { SDL_GetWindowProperties(raw) };
        let android_window = AndroidWindowRef::acquire(props);
        let native =
            NativeHandles { android_window: android_window.get(), ..self.inner.native_handles(props) };
        // On error `android_window` drops here, releasing the reference just taken.
        let window = native.window_handle(WindowSystem::CURRENT)?;
        let display = native.display_handle(WindowSystem::CURRENT)?;
        Ok(SurfaceHandle {
            window,
            display,
            metal_layer: self.inner.metal_layer,
            _android_window: android_window,
            owner: Rc::clone(&self.inner),
        })
    }

    /// Starts sending [`Event::Text`](crate::Event::Text) for this window, for a text field
    /// that has focus: typed characters and input-method commits. On iOS and Android this also
    /// shows the on-screen keyboard, set up for `kind`. Off by default, so games get key
    /// events alone.
    pub fn start_text_input(&self, kind: TextInputKind) {
        let Some(raw) = self.raw() else { return };
        let (capitalization, autocorrect) = match kind {
            TextInputKind::Verbatim => (SDL_CAPITALIZE_NONE, false),
            TextInputKind::Prose => (SDL_CAPITALIZE_SENTENCES, true),
        };
        // SAFETY: SDL is initialized; a zero id means the properties couldn't be created.
        let props = unsafe { SDL_CreateProperties() };
        let started = if props.0 == 0 {
            // SAFETY: the window is live and this is the main thread.
            unsafe { SDL_StartTextInput(raw) }
        } else {
            // SAFETY: `props` is live until destroyed below; the names are SDL's static
            // property constants; the window is live and this is the main thread.
            unsafe {
                SDL_SetNumberProperty(
                    props,
                    SDL_PROP_TEXTINPUT_TYPE_NUMBER,
                    SDL_TEXTINPUT_TYPE_TEXT.0.into(),
                );
                SDL_SetNumberProperty(
                    props,
                    SDL_PROP_TEXTINPUT_CAPITALIZATION_NUMBER,
                    capitalization.0.into(),
                );
                SDL_SetBooleanProperty(props, SDL_PROP_TEXTINPUT_AUTOCORRECT_BOOLEAN, autocorrect);
                let started = SDL_StartTextInputWithProperties(raw, props);
                SDL_DestroyProperties(props);
                started
            }
        };
        if !started {
            tracing::warn!(target: LOG_TARGET, error = %sdl::last_error(), "SDL_StartTextInput failed");
        }
    }

    /// Stops text input and hides the on-screen keyboard.
    pub fn stop_text_input(&self) {
        let Some(raw) = self.raw() else { return };
        // SAFETY: the window is live and this is the main thread.
        if !unsafe { SDL_StopTextInput(raw) } {
            tracing::warn!(target: LOG_TARGET, error = %sdl::last_error(), "SDL_StopTextInput failed");
        }
    }

    pub fn is_text_input_active(&self) -> bool {
        // SAFETY: the window is live.
        self.raw().is_some_and(|raw| unsafe { SDL_TextInputActive(raw) })
    }

    /// Tells the input method where the focused text field is, in window coordinates, and
    /// where in it the cursor is (horizontally, from its left edge), so candidate lists and
    /// the on-screen keyboard keep clear of it.
    pub fn set_text_input_area(&self, area: Rect, cursor_x: i32) {
        let Some(raw) = self.raw() else { return };
        let rect = SDL_Rect {
            x: area.x,
            y: area.y,
            w: c_int::try_from(area.width).unwrap_or(c_int::MAX),
            h: c_int::try_from(area.height).unwrap_or(c_int::MAX),
        };
        // SAFETY: the window is live and `rect` outlives the call, which copies it.
        if !unsafe { SDL_SetTextInputArea(raw, &rect, cursor_x) } {
            tracing::debug!(target: LOG_TARGET, error = %sdl::last_error(), "SDL_SetTextInputArea failed");
        }
    }
}

impl WindowInner {
    /// Whether the window and the objects made with it still exist: the run it was made in is
    /// still going. When a run ends, SDL shuts down and destroys them all.
    fn is_live(&self) -> bool {
        self.run.is_current()
    }

    /// Reads the native objects SDL exposes for this window, except Android's native
    /// window, which [`AndroidWindowRef`] reads under the property lock.
    fn native_handles(&self, props: SDL_PropertiesID) -> NativeHandles {
        let pointer = |name| {
            // SAFETY: `name` is one of SDL's static property-name constants; reading an
            // absent property returns the null default. SDL locks properties internally.
            NonNull::new(unsafe { SDL_GetPointerProperty(props, name, ptr::null_mut()) })
        };
        let number = |name| {
            // SAFETY: as above.
            unsafe { SDL_GetNumberProperty(props, name, 0) }
        };
        NativeHandles {
            metal_view: self.metal_view,
            win32_hwnd: pointer(SDL_PROP_WINDOW_WIN32_HWND_POINTER),
            win32_hinstance: pointer(SDL_PROP_WINDOW_WIN32_INSTANCE_POINTER),
            wayland_display: pointer(SDL_PROP_WINDOW_WAYLAND_DISPLAY_POINTER),
            wayland_surface: pointer(SDL_PROP_WINDOW_WAYLAND_SURFACE_POINTER),
            x11_display: pointer(SDL_PROP_WINDOW_X11_DISPLAY_POINTER),
            x11_screen: number(SDL_PROP_WINDOW_X11_SCREEN_NUMBER),
            x11_window: number(SDL_PROP_WINDOW_X11_WINDOW_NUMBER),
            android_window: None,
        }
    }
}

impl Drop for WindowInner {
    fn drop(&mut self) {
        // SAFETY: SDL_WasInit has no preconditions.
        let video_alive = unsafe { SDL_WasInit(SDL_INIT_VIDEO) }.0 & SDL_INIT_VIDEO.0 != 0;
        if !self.is_live() || !video_alive {
            // SDL_Quit already destroyed every window and view; touching them now would
            // be a use-after-free. Only possible if the app kept the window past its run,
            // and also when a later run has started SDL again, which is why the run is
            // checked and not only SDL (review PA-005).
            return;
        }
        if let Some(view) = self.metal_view {
            // SAFETY: the view was created for this window and is destroyed exactly once,
            // before its window.
            unsafe { SDL_Metal_DestroyView(view.as_ptr()) };
        }
        // SAFETY: the last owner is going away and nothing uses the window after this.
        unsafe { SDL_DestroyWindow(self.raw.as_ptr()) };
    }
}

/// The native objects a GPU surface is created from, retained within the app run while this
/// value exists. SDL destroys them when that run ends regardless of remaining Rust owners.
///
/// Take one with [`Window::surface_handle`], create the surface from it, and keep it for
/// exactly as long as that surface: drop the surface first, then the handle. Never keep
/// a raw handle obtained from it any longer than the `SurfaceHandle` itself.
///
/// Building the renderer's `SurfaceTarget` from it:
///
/// ```no_run
/// # use std::{ffi::c_void, ptr::NonNull};
/// # use sapphire_platform::SurfaceHandle;
/// # use sapphire_platform::raw_window_handle::{
/// #     HandleError, RawDisplayHandle, RawWindowHandle,
/// # };
/// # enum SurfaceTarget {
/// #     CoreAnimationLayer(NonNull<c_void>),
/// #     Raw { window: RawWindowHandle, display: RawDisplayHandle },
/// # }
/// fn surface_target(handle: &SurfaceHandle) -> Result<SurfaceTarget, HandleError> {
///     Ok(match handle.metal_layer() {
///         Some(layer) => SurfaceTarget::CoreAnimationLayer(layer),
///         None => SurfaceTarget::Raw {
///             window: handle.raw_window_handle()?,
///             display: handle.raw_display_handle()?,
///         },
///     })
/// }
/// ```
///
/// - **Apple:** [`metal_layer`](Self::metal_layer) is the `CAMetalLayer` of the SDL Metal
///   view created with the window. It is the same layer for the window's whole life,
///   including across background / foreground. The raw accessors report that view as an
///   AppKit / UIKit raw handle, for tools that want a view.
/// - **Windows, Linux:** `metal_layer` is `None`; the raw accessors report the Win32
///   `HWND` / `HINSTANCE`, the Wayland `wl_surface` / `wl_display`, or the Xlib `Window` /
///   `Display` (SDL picks Wayland or X11 at startup).
/// - **Android:** the window handle is the `ANativeWindow`, and the `SurfaceHandle`
///   holds its own reference to it. Android still destroys the window's surface on every
///   trip to the background (presenting then fails as lost), but the pointer stays valid,
///   so wgpu never touches freed memory. Drop the surface and this handle on
///   `WillEnterBackground`, and take a new handle on `DidEnterForeground`: the OS hands
///   the app a different `ANativeWindow` each time (see
///   [`LifecycleEvent`](crate::LifecycleEvent)). While a handle holds it, the window asks the
///   display for the rate set with [`Platform::set_frame_rate`](crate::Platform::set_frame_rate)
///   (`ANativeWindow_setFrameRate`, Android 11 and later).
///
/// The handle also keeps the SDL window itself alive, so the native objects stay valid
/// even if the [`Window`] is dropped first.
///
/// It can't keep them past the app's run: SDL destroys every window, view and display
/// connection as it shuts down. A handle kept past its run (in a thread-local, say) reports
/// [`HandleError::Unavailable`] and no layer from then on, also in a later run (review PA-005).
/// Raw values copied from it cannot be revoked: the consumer must stop using them before the
/// run ends, and keep this owner until any GPU surface is destroyed. These snapshots deliberately
/// do not implement `HasWindowHandle` / `HasDisplayHandle`: a Rust borrow of an escaped owner
/// cannot keep SDL's app run alive, as those traits' borrowed-handle safety contracts require.
/// Surface creation therefore crosses the renderer's explicit unsafe lifetime boundary.
///
/// ```compile_fail
/// use sapphire_platform::{SurfaceHandle, raw_window_handle::HasWindowHandle};
/// fn safe_borrow(handle: &SurfaceHandle) {
///     let _ = HasWindowHandle::window_handle(handle);
/// }
/// ```
#[derive(Debug)]
pub struct SurfaceHandle {
    window: RawWindowHandle,
    display: RawDisplayHandle,
    metal_layer: Option<NonNull<c_void>>,
    _android_window: AndroidWindowRef,
    owner: Rc<WindowInner>,
}

impl SurfaceHandle {
    /// The `CAMetalLayer` to render into on Apple platforms; `None` elsewhere, and once the run
    /// the handle was taken in has ended.
    pub fn metal_layer(&self) -> Option<NonNull<c_void>> {
        self.metal_layer.filter(|_| self.owner.is_live())
    }

    /// Copies the raw window handle if this app run is still live. This is an instant snapshot,
    /// not a borrowed validity guarantee. Any unsafe consumer must keep this owner alive and
    /// stop using the native objects before the app run ends.
    pub fn raw_window_handle(&self) -> Result<RawWindowHandle, HandleError> {
        if !self.owner.is_live() {
            return Err(HandleError::Unavailable);
        }
        Ok(self.window)
    }

    /// Copies the raw display handle if this app run is still live. Display connections belong
    /// to SDL and are destroyed when the run ends, regardless of this owner's Rust lifetime.
    pub fn raw_display_handle(&self) -> Result<RawDisplayHandle, HandleError> {
        if !self.owner.is_live() {
            return Err(HandleError::Unavailable);
        }
        Ok(self.display)
    }
}

/// A reference of our own to Android's `ANativeWindow`, so the window can't be freed
/// while a GPU surface uses it. Always empty on other targets.
#[derive(Debug)]
struct AndroidWindowRef(Option<NonNull<c_void>>);

impl AndroidWindowRef {
    /// Reads the window's `ANativeWindow` and takes a reference to it.
    #[cfg(target_os = "android")]
    fn acquire(props: SDL_PropertiesID) -> Self {
        use sdl3_sys::properties::{SDL_LockProperties, SDL_UnlockProperties};
        use sdl3_sys::video::SDL_PROP_WINDOW_ANDROID_WINDOW_POINTER;

        // SDL's `onNativeSurfaceDestroyed` runs on Android's UI thread: it clears this
        // property under the property lock and only then releases SDL's own reference.
        // Holding the same lock across read and acquire means we either read null or
        // take our reference while SDL's is still held.
        // SAFETY: `props` belongs to a live window.
        if !unsafe { SDL_LockProperties(props) } {
            return Self(None);
        }
        // SAFETY: as above; the lock is held.
        let window = NonNull::new(unsafe {
            SDL_GetPointerProperty(props, SDL_PROP_WINDOW_ANDROID_WINDOW_POINTER, ptr::null_mut())
        });
        if let Some(window) = window {
            // SAFETY: SDL still holds its reference (see above), so the window is alive.
            unsafe { ndk::ANativeWindow_acquire(window.as_ptr()) };
        }
        // SAFETY: locked above.
        unsafe { SDL_UnlockProperties(props) };
        if let Some(window) = window {
            // The window the app renders to asks the display for the target frame rate (ADR 0004).
            crate::android_loop::window_acquired(window);
        }
        Self(window)
    }

    #[cfg(not(target_os = "android"))]
    fn acquire(_props: SDL_PropertiesID) -> Self {
        Self(None)
    }

    fn get(&self) -> Option<NonNull<c_void>> {
        self.0
    }
}

#[cfg(target_os = "android")]
impl Drop for AndroidWindowRef {
    fn drop(&mut self) {
        if let Some(window) = self.0 {
            crate::android_loop::window_released(window);
            // SAFETY: the reference was taken in `acquire` and is released exactly once.
            unsafe { ndk::ANativeWindow_release(window.as_ptr()) };
        }
    }
}

#[cfg(target_os = "android")]
mod ndk {
    use std::ffi::c_void;

    #[link(name = "android")]
    unsafe extern "C" {
        pub fn ANativeWindow_acquire(window: *mut c_void);
        pub fn ANativeWindow_release(window: *mut c_void);
    }
}

/// Points per window coordinate, for a window of this [`Window::pixel_density`] and
/// [`Window::display_scale`]. A point is `pixels / display scale` on every platform, so a distance
/// in points is about the same size under a thumb on any screen, while what a window coordinate is
/// depends on the platform: a point on iOS and a Mac, a pixel on Android, Windows and X11. So this is
/// 1 on an iPhone or a Retina Mac and a third on a 3× Android phone. A scale that isn't positive, as
/// a window that's gone reports, reads as 1.
#[must_use]
pub fn points_per_coordinate(pixel_density: f32, display_scale: f32) -> f32 {
    let points = pixel_density / display_scale;
    if points.is_finite() && points > 0.0 { points } else { 1.0 }
}

fn to_size(width: c_int, height: c_int) -> Size {
    Size { width: u32::try_from(width).unwrap_or(0), height: u32::try_from(height).unwrap_or(0) }
}

/// [`Window::surface_size`] of a window of `pixels` with SDL's `flags`. A phone's is marked minimized until the app is
/// back in front, which is when its surface is made again, so its size there stands.
fn surface_size(pixels: Size, flags: SDL_WindowFlags, os: Os) -> Size {
    let phone = matches!(os, Os::Ios | Os::Android);
    if !phone && (flags & SDL_WINDOW_MINIMIZED).0 != 0 { Size::default() } else { pixels }
}

/// The window-system family of the compilation target, deciding how SDL's window
/// properties map to raw-window-handle types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowSystem {
    AppKit,
    UiKit,
    Win32,
    Android,
    /// Linux and other free Unixes: Wayland or X11, chosen by SDL at runtime.
    Unix,
}

impl WindowSystem {
    const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::AppKit
    } else if cfg!(target_os = "ios") {
        Self::UiKit
    } else if cfg!(target_os = "windows") {
        Self::Win32
    } else if cfg!(target_os = "android") {
        Self::Android
    } else {
        Self::Unix
    };
}

/// Snapshot of the native objects behind a window. Kept separate from SDL so the
/// mapping to raw-window-handle can be tested on any host.
#[derive(Clone, Copy, Debug, Default)]
struct NativeHandles {
    metal_view: Option<NonNull<c_void>>,
    win32_hwnd: Option<NonNull<c_void>>,
    win32_hinstance: Option<NonNull<c_void>>,
    wayland_display: Option<NonNull<c_void>>,
    wayland_surface: Option<NonNull<c_void>>,
    x11_display: Option<NonNull<c_void>>,
    x11_screen: i64,
    x11_window: i64,
    android_window: Option<NonNull<c_void>>,
}

impl NativeHandles {
    fn x11_window(&self) -> Option<c_ulong> {
        c_ulong::try_from(self.x11_window).ok().filter(|&xid| xid != 0)
    }

    fn window_handle(&self, system: WindowSystem) -> Result<RawWindowHandle, HandleError> {
        match system {
            WindowSystem::AppKit => {
                let view = self.metal_view.ok_or(HandleError::Unavailable)?;
                Ok(AppKitWindowHandle::new(view).into())
            }
            WindowSystem::UiKit => {
                let view = self.metal_view.ok_or(HandleError::Unavailable)?;
                Ok(UiKitWindowHandle::new(view).into())
            }
            WindowSystem::Win32 => {
                let hwnd = self.win32_hwnd.and_then(|p| NonZeroIsize::new(p.as_ptr().addr().cast_signed()));
                let mut handle = Win32WindowHandle::new(hwnd.ok_or(HandleError::Unavailable)?);
                handle.hinstance =
                    self.win32_hinstance.and_then(|p| NonZeroIsize::new(p.as_ptr().addr().cast_signed()));
                Ok(handle.into())
            }
            WindowSystem::Android => {
                // None while the app is in the background (see `LifecycleEvent`).
                let window = self.android_window.ok_or(HandleError::Unavailable)?;
                Ok(AndroidNdkWindowHandle::new(window).into())
            }
            WindowSystem::Unix => {
                if let Some(surface) = self.wayland_surface {
                    Ok(WaylandWindowHandle::new(surface).into())
                } else if let Some(xid) = self.x11_window() {
                    Ok(XlibWindowHandle::new(xid).into())
                } else {
                    // An SDL video driver with no raw-window-handle equivalent
                    // (offscreen, KMSDRM).
                    Err(HandleError::NotSupported)
                }
            }
        }
    }

    fn display_handle(&self, system: WindowSystem) -> Result<RawDisplayHandle, HandleError> {
        match system {
            WindowSystem::AppKit => Ok(AppKitDisplayHandle::new().into()),
            WindowSystem::UiKit => Ok(UiKitDisplayHandle::new().into()),
            WindowSystem::Win32 => Ok(WindowsDisplayHandle::new().into()),
            WindowSystem::Android => Ok(AndroidDisplayHandle::new().into()),
            WindowSystem::Unix => {
                if self.wayland_surface.is_some() {
                    let display = self.wayland_display.ok_or(HandleError::Unavailable)?;
                    Ok(WaylandDisplayHandle::new(display).into())
                } else if self.x11_window().is_some() {
                    let screen = c_int::try_from(self.x11_screen).unwrap_or(0);
                    Ok(XlibDisplayHandle::new(self.x11_display, screen).into())
                } else {
                    Err(HandleError::NotSupported)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(addr: usize) -> Option<NonNull<c_void>> {
        NonNull::new(ptr::without_provenance_mut(addr))
    }

    /// As each platform's SDL reports them: density × content scale is the display scale.
    #[test]
    fn a_coordinate_is_a_point_on_apple_platforms_and_a_pixel_elsewhere() {
        let cases = [
            ("iPhone", 3.0, 3.0, 1.0),
            ("Retina Mac", 2.0, 2.0, 1.0),
            ("a Mac at 1x", 1.0, 1.0, 1.0),
            ("Android at 3x", 1.0, 3.0, 1.0 / 3.0),
            ("Android at 2.625x, an emulator's 420 dpi", 1.0, 2.625, 1.0 / 2.625),
            ("Windows at 150%", 1.0, 1.5, 1.0 / 1.5),
        ];
        for (what, density, scale, points) in cases {
            assert_eq!(points_per_coordinate(density, scale), points, "{what}");
        }
        for (density, scale) in [(0.0, 0.0), (1.0, 0.0), (0.0, 2.0), (f32::NAN, 2.0), (1.0, f32::NAN)] {
            assert_eq!(points_per_coordinate(density, scale), 1.0, "{density} over {scale}");
        }
    }

    #[test]
    fn apple_handles_use_the_metal_view() {
        let native = NativeHandles { metal_view: fake(0x10), ..Default::default() };
        assert!(matches!(
            native.window_handle(WindowSystem::AppKit),
            Ok(RawWindowHandle::AppKit(h)) if h.ns_view == fake(0x10).unwrap()
        ));
        assert!(matches!(native.window_handle(WindowSystem::UiKit), Ok(RawWindowHandle::UiKit(_))));
        assert!(matches!(native.display_handle(WindowSystem::UiKit), Ok(RawDisplayHandle::UiKit(_))));
    }

    #[test]
    fn win32_handle_carries_hinstance() {
        let native =
            NativeHandles { win32_hwnd: fake(0x1234), win32_hinstance: fake(0x400000), ..Default::default() };
        let Ok(RawWindowHandle::Win32(handle)) = native.window_handle(WindowSystem::Win32) else {
            panic!("expected a Win32 handle")
        };
        assert_eq!(handle.hwnd.get(), 0x1234);
        assert_eq!(handle.hinstance.map(NonZeroIsize::get), Some(0x400000));
        assert!(matches!(native.display_handle(WindowSystem::Win32), Ok(RawDisplayHandle::Windows(_))));
    }

    #[test]
    fn unix_prefers_wayland_then_x11() {
        let wayland =
            NativeHandles { wayland_surface: fake(0x20), wayland_display: fake(0x30), ..Default::default() };
        assert!(matches!(wayland.window_handle(WindowSystem::Unix), Ok(RawWindowHandle::Wayland(_))));
        assert!(matches!(
            wayland.display_handle(WindowSystem::Unix),
            Ok(RawDisplayHandle::Wayland(h)) if h.display == fake(0x30).unwrap()
        ));

        let x11 = NativeHandles {
            x11_display: fake(0x40),
            x11_screen: 1,
            x11_window: 0x5000,
            ..Default::default()
        };
        assert!(matches!(
            x11.window_handle(WindowSystem::Unix),
            Ok(RawWindowHandle::Xlib(h)) if h.window == 0x5000
        ));
        assert!(matches!(
            x11.display_handle(WindowSystem::Unix),
            Ok(RawDisplayHandle::Xlib(h)) if h.screen == 1 && h.display == fake(0x40)
        ));

        let headless = NativeHandles::default();
        assert!(matches!(headless.window_handle(WindowSystem::Unix), Err(HandleError::NotSupported)));
    }

    #[test]
    fn a_minimized_desktop_window_has_nothing_to_draw_on() {
        let pixels = Size { width: 1600, height: 900 };
        let shown = SDL_WINDOW_RESIZABLE | SDL_WINDOW_HIGH_PIXEL_DENSITY;
        for os in [Os::Windows, Os::Linux, Os::MacOs] {
            assert_eq!(surface_size(pixels, shown, os), pixels, "{os:?}");
            assert_eq!(surface_size(pixels, shown | SDL_WINDOW_MINIMIZED, os), Size::default(), "{os:?}");
        }
        for os in [Os::Ios, Os::Android] {
            assert_eq!(surface_size(pixels, shown | SDL_WINDOW_MINIMIZED, os), pixels, "{os:?}");
        }
    }

    /// Review PA-005: a window and surface handle kept past the run they were made in lend no
    /// native object, since SDL destroyed them all as it shut down. SDL's dummy video driver
    /// makes no window on Apple targets (they all have Metal views), so the window here is
    /// made up: its pointers are never dereferenced, and once its run has ended nothing calls
    /// SDL with them, its drop included.
    #[test]
    fn handles_kept_past_their_run_are_unavailable() {
        let inner = Rc::new(WindowInner {
            raw: fake(0x60).expect("non-null").cast(),
            id: WindowId(7),
            metal_view: fake(0x70),
            metal_layer: fake(0x80),
            run: RunId::current(),
        });
        let native = NativeHandles {
            metal_view: fake(0x70),
            win32_hwnd: fake(0x90),
            wayland_surface: fake(0xa0),
            wayland_display: fake(0xb0),
            android_window: fake(0xc0),
            ..Default::default()
        };
        let handle = SurfaceHandle {
            window: native.window_handle(WindowSystem::CURRENT).expect("a window handle"),
            display: native.display_handle(WindowSystem::CURRENT).expect("a display handle"),
            metal_layer: inner.metal_layer,
            _android_window: AndroidWindowRef(None),
            owner: Rc::clone(&inner),
        };
        let window = Window { inner };
        assert!(handle.raw_window_handle().is_ok() && handle.raw_display_handle().is_ok(), "the run goes on");
        assert_eq!(handle.metal_layer(), fake(0x80));

        // The app quits: SDL is about to shut down.
        crate::app::end_run();
        assert!(matches!(handle.raw_window_handle(), Err(HandleError::Unavailable)));
        assert!(matches!(handle.raw_display_handle(), Err(HandleError::Unavailable)));
        assert_eq!(handle.metal_layer(), None);
        assert!(matches!(window.surface_handle(), Err(HandleError::Unavailable)));
        assert_eq!((window.size(), window.pixel_size()), (Size::default(), Size::default()));
        assert_eq!(window.surface_size(), Size::default());
        assert_eq!((window.pixel_density(), window.display_scale()), (0.0, 0.0));
        assert_eq!(window.safe_area(), Rect::default());
        assert!(!window.is_text_input_active());
        assert!(!window.has_keyboard_focus());
        window.set_relative_mouse(true);
        window.start_text_input(TextInputKind::Prose);
        window.set_text_input_area(Rect::default(), 0);
        window.stop_text_input();
        assert_eq!(window.id(), WindowId(7), "the id stays, for matching events already queued");
        // Dropping both last touches nothing either: SDL destroyed them.
        drop((handle, window));
    }

    #[test]
    fn android_window_is_unavailable_while_backgrounded() {
        let backgrounded = NativeHandles::default();
        assert!(matches!(backgrounded.window_handle(WindowSystem::Android), Err(HandleError::Unavailable)));
        let foreground = NativeHandles { android_window: fake(0x50), ..Default::default() };
        assert!(matches!(
            foreground.window_handle(WindowSystem::Android),
            Ok(RawWindowHandle::AndroidNdk(_))
        ));
        assert!(matches!(foreground.display_handle(WindowSystem::Android), Ok(RawDisplayHandle::Android(_))));
    }
}

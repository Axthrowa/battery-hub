// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The HUD's window: a layered Win32 popup on a thread of its own, drawn
//! with Direct2D into a bitmap that `UpdateLayeredWindow` puts on screen, so
//! the corners and the opacity are real transparency.
//!
//! - Drags anywhere move it (`HTCAPTION`); a device's picture is a button
//!   when that device has settings.
//! - It never takes the keyboard from a game (`WS_EX_NOACTIVATE`).
//! - It repaints when told to (`redraw`), every 5 s while showing devices in
//!   turn, and four times a second only while something charges.
//!
//! The layout follows the web HUD it replaces, in its CSS pixels ("units"),
//! scaled by the monitor's DPI.

#[cfg(windows)]
pub(crate) use imp::{close, is_open, open, redraw};

#[cfg(not(windows))]
mod fallback {
    pub(crate) fn open(_place: tauri::PhysicalPosition<i32>) {}
    pub(crate) fn close() {}
    pub(crate) fn redraw() {}
    pub(crate) fn is_open() -> bool {
        false
    }
}
#[cfg(not(windows))]
pub(crate) use fallback::{close, is_open, open, redraw};

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::sync::Mutex;

    use tauri::PhysicalPosition;
    use windows::core::w;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
        D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED,
        DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_EXTRA_BOLD,
        DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_METRICS,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowRect, KillTimer,
        LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetCursor, SetTimer, SetWindowPos, ShowWindow,
        TranslateMessage, UpdateLayeredWindow, HTCAPTION, HTCLIENT, IDC_HAND, IDC_SIZEALL, MA_NOACTIVATE, MSG,
        SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
        WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOVE, WM_NCHITTEST, WM_SETCURSOR, WM_TIMER,
        WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    use crate::hud::{self, Row, View};
    use crate::hud_art::{self, Art, BATTERY_ICON, PICTURE_H, PICTURE_W};
    use crate::LockExt;

    /// The window's handle, or one of the three states below.
    static HWND_NOW: Mutex<isize> = Mutex::new(CLOSED);
    const CLOSED: isize = 0;
    /// Its thread is making the window. Never a handle to post to: to Windows
    /// -1 means every window on the desktop, other programs' included.
    const OPENING: isize = -1;
    /// Switched off before the window was there; its thread puts it away.
    const CANCELLED: isize = -2;
    const WM_REDRAW: u32 = WM_APP + 1;
    /// Not in the `windows` crate's WindowsAndMessaging module.
    const WM_MOUSELEAVE: u32 = 0x02A3;
    const TIMER_CYCLE: usize = 1;
    const TIMER_CHARGE: usize = 2;
    const CYCLE_MS: u32 = 5000;
    const CHARGE_STEP_MS: u32 = 250;

    // Layout, in units (see `hud.css` before the move).
    const BORDER: f32 = 1.0;
    const PAD_Y: f32 = 3.0;
    const PAD_X: f32 = 2.0;
    const ROW_PAD_X: f32 = 2.0;
    const ROW_H: f32 = 32.0;
    const ROW_GAP: f32 = 2.0;
    const GAP: f32 = 3.0;
    const BATTERY_W: f32 = 38.0;
    const BATTERY_H: f32 = 22.0;
    const RADIUS: f32 = 12.0;
    const FONT_SIZE: f32 = 12.0;
    /// The widest level there is: room for it is always kept, so the window
    /// never changes its width.
    const WIDEST_LEVEL: &str = "~100%";

    /// The window to post to, if it is there.
    fn window_in(state: isize) -> Option<HWND> {
        (!matches!(state, CLOSED | OPENING | CANCELLED)).then_some(HWND(state as *mut _))
    }

    /// Asks for the window. True when the caller has to start its thread; one
    /// that was told to give up takes the window back up instead.
    fn claim(state: &mut isize) -> bool {
        let closed = *state == CLOSED;
        if closed || *state == CANCELLED {
            *state = OPENING;
        }
        closed
    }

    /// The window is made. False when it was switched off meanwhile.
    fn publish(state: &mut isize, window: isize) -> bool {
        let wanted = *state == OPENING;
        *state = if wanted { window } else { CLOSED };
        wanted
    }

    /// Gives the window up, and returns it when it has to be told to close.
    fn release(state: &mut isize) -> Option<HWND> {
        let window = window_in(*state);
        *state = if matches!(*state, OPENING | CANCELLED) { CANCELLED } else { CLOSED };
        window
    }

    pub(crate) fn is_open() -> bool {
        !matches!(*HWND_NOW.locked(), CLOSED | CANCELLED)
    }

    /// Not while the window is being made: its first paint comes after.
    pub(crate) fn redraw() {
        let window = window_in(*HWND_NOW.locked());
        if let Some(window) = window {
            // SAFETY: posting to a window handle is safe even if it has just closed.
            let _ = unsafe { PostMessageW(Some(window), WM_REDRAW, WPARAM(0), LPARAM(0)) };
        }
    }

    pub(crate) fn close() {
        let window = release(&mut HWND_NOW.locked());
        if let Some(window) = window {
            // SAFETY: as above.
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }

    pub(crate) fn open(place: PhysicalPosition<i32>) {
        // Claimed before the thread starts so two quick calls open one window.
        if !claim(&mut HWND_NOW.locked()) {
            return;
        }
        let failed = |err: &dyn std::fmt::Display| {
            *HWND_NOW.locked() = CLOSED;
            crate::devices::diagnostics::emit_line(&format!("[hud] could not open: {err}"));
        };
        let thread = std::thread::Builder::new().name("hud".into()).spawn(move || {
            // An error comes before the window is published, so it is this
            // thread's own claim that `failed` drops.
            if let Err(err) = run(place) {
                failed(&err);
            }
        });
        if let Err(err) = thread {
            failed(&err);
        }
    }

    /// Everything the window thread keeps between messages.
    struct Painter {
        target: ID2D1DCRenderTarget,
        text: IDWriteFactory,
        level_font: IDWriteTextFormat,
        empty_font: IDWriteTextFormat,
        /// Rows on screen now, and where their pictures are (units).
        shown: Vec<(Row, D2D_RECT_F)>,
        /// The device under the mouse, by id: rows move when devices come and go.
        hovered: Option<String>,
        turn: usize,
        step: u32,
        cycling: bool,
        charging: bool,
    }

    thread_local! {
        static PAINTER: RefCell<Option<Painter>> = const { RefCell::new(None) };
    }

    fn run(place: PhysicalPosition<i32>) -> windows::core::Result<()> {
        // SAFETY: plain Win32 window creation and a message loop on this thread.
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = w!("BatteryHubHud");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_SIZEALL)?,
                ..Default::default()
            };
            // A second open after a close finds the class already there.
            RegisterClassW(&wc);
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class,
                w!("Battery Hub HUD"),
                WS_POPUP,
                place.x,
                place.y,
                40,
                40,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                // The default loads the graphics card's driver into the process:
                // about 50 MB for a window this small, which is no faster.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 0.0,
                dpiY: 0.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = factory.CreateDCRenderTarget(&props)?;
            let text: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let level_font = font(&text, DWRITE_FONT_WEIGHT_EXTRA_BOLD)?;
            let empty_font = font(&text, DWRITE_FONT_WEIGHT_NORMAL)?;
            PAINTER.with(|cell| {
                *cell.borrow_mut() = Some(Painter {
                    target,
                    text,
                    level_font,
                    empty_font,
                    shown: Vec::new(),
                    hovered: None,
                    turn: 0,
                    step: 0,
                    cycling: false,
                    charging: false,
                });
            });
            let wanted = publish(&mut HWND_NOW.locked(), window.0 as isize);
            if wanted {
                paint(window);
                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            } else {
                let _ = DestroyWindow(window);
            }
            PAINTER.with(|cell| cell.borrow_mut().take());
        }
        Ok(())
    }

    fn color(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: ((rgb >> 16) & 255) as f32 / 255.0,
            g: ((rgb >> 8) & 255) as f32 / 255.0,
            b: (rgb & 255) as f32 / 255.0,
            a: alpha,
        }
    }

    fn rect(left: f32, top: f32, width: f32, height: f32) -> D2D_RECT_F {
        D2D_RECT_F { left, top, right: left + width, bottom: top + height }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn font(factory: &IDWriteFactory, weight: DWRITE_FONT_WEIGHT) -> windows::core::Result<IDWriteTextFormat> {
        // SAFETY: a DirectWrite call with a valid factory.
        unsafe {
            factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                FONT_SIZE,
                w!("en-us"),
            )
        }
    }

    /// A text laid out with no wrapping, and its width in units.
    fn layout(factory: &IDWriteFactory, text: &str, format: &IDWriteTextFormat) -> Option<(IDWriteTextLayout, f32, f32)> {
        // SAFETY: DirectWrite calls with a valid factory and format.
        unsafe {
            let layout = factory.CreateTextLayout(&wide(text), format, 1000.0, 100.0).ok()?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics).ok()?;
            Some((layout, metrics.widthIncludingTrailingWhitespace, metrics.height))
        }
    }

    fn draw_art(target: &ID2D1RenderTarget, art: &Art, place: &D2D_RECT_F) {
        // SAFETY: the bitmap is made from `art`'s own premultiplied BGRA rows.
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            if let Ok(bitmap) = target.CreateBitmap(
                D2D_SIZE_U { width: art.width, height: art.height },
                Some(art.bgra.as_ptr().cast()),
                art.width * 4,
                &props,
            ) {
                target.DrawBitmap(&bitmap, Some(place), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        }
    }

    /// The rows the window shows now: one at a time in turn when cycling.
    fn rows_now(view: &View, turn: usize) -> Vec<Row> {
        if view.cycle && !view.rows.is_empty() {
            view.rows.get(turn % view.rows.len()).cloned().into_iter().collect()
        } else {
            view.rows.clone()
        }
    }

    /// Lay out, draw and put on screen. The window is resized to fit.
    fn paint(window: HWND) {
        let view = hud::view();
        let (opacity, background) = hud::look();
        let op = f32::from(opacity) / 100.0;
        let (r, g, b) = ((background >> 16) & 255, (background >> 8) & 255, background & 255);
        let light = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32 > 150.0;
        // SAFETY: window and GDI/Direct2D calls on the window's own thread.
        unsafe {
            let scale = GetDpiForWindow(window).max(96) as f32 / 96.0;
            PAINTER.with(|cell| {
                let Ok(mut cell) = cell.try_borrow_mut() else { return };
                let Some(painter) = cell.as_mut() else { return };
                let rows = rows_now(&view, painter.turn);

                let text_w = layout(&painter.text, WIDEST_LEVEL, &painter.level_font).map_or(38.0, |l| l.1);
                let texts: Vec<_> = rows.iter().map(|row| layout(&painter.text, &row.text, &painter.level_font)).collect();
                let empty = if rows.is_empty() { layout(&painter.text, "—", &painter.empty_font) } else { None };
                let left = BORDER + PAD_X + ROW_PAD_X;
                let width = left + PICTURE_W as f32 + GAP + BATTERY_W + GAP + text_w + ROW_PAD_X + PAD_X + BORDER;
                let height = match &empty {
                    Some((_, _, h)) => BORDER * 2.0 + 8.0 + h,
                    None => {
                        let n = rows.len() as f32;
                        BORDER * 2.0 + PAD_Y * 2.0 + n * ROW_H + (n - 1.0) * ROW_GAP
                    }
                };
                let px_w = (width * scale).ceil() as i32;
                let px_h = (height * scale).ceil() as i32;

                let screen = GetDC(None);
                let memory = CreateCompatibleDC(Some(screen));
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: px_w,
                        biHeight: -px_h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let Ok(bitmap): windows::core::Result<HBITMAP> =
                    CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                else {
                    let _ = DeleteDC(memory);
                    ReleaseDC(None, screen);
                    return;
                };
                let old = SelectObject(memory, bitmap.into());

                let target = &painter.target;
                let bound = RECT { left: 0, top: 0, right: px_w, bottom: px_h };
                if target.BindDC(memory, &bound).is_ok() {
                    target.SetDpi(96.0 * scale, 96.0 * scale);
                    target.BeginDraw();
                    target.Clear(Some(&color(0, 0.0)));
                    let plain: &ID2D1RenderTarget = target;
                    let frame = D2D1_ROUNDED_RECT {
                        rect: rect(BORDER / 2.0, BORDER / 2.0, width - BORDER, height - BORDER),
                        radiusX: RADIUS,
                        radiusY: RADIUS,
                    };
                    if let Ok(brush) = plain.CreateSolidColorBrush(&color(background, 0.92 * op), None) {
                        plain.FillRoundedRectangle(&frame, &brush);
                    }
                    let edge = if light { color(0x14_1e_2d, 0.2 * op) } else { color(0xce_e2_f6, 0.16 * op) };
                    if let Ok(brush) = plain.CreateSolidColorBrush(&edge, None) {
                        plain.DrawRoundedRectangle(&frame, &brush, BORDER, None);
                    }

                    painter.shown.clear();
                    painter.charging = false;
                    if let Some((layout, w, h)) = &empty {
                        let tint = if light { 0x4b_55_63 } else { 0x8b_9b_b4 };
                        if let Ok(brush) = plain.CreateSolidColorBrush(&color(tint, 1.0), None) {
                            let at = windows_numerics::Vector2 { X: (width - w) / 2.0, Y: (height - h) / 2.0 };
                            plain.DrawTextLayout(at, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                        }
                    }
                    let batteries = hud_art::batteries();
                    for (index, (row, text)) in rows.iter().zip(&texts).enumerate() {
                        let top = BORDER + PAD_Y + index as f32 * (ROW_H + ROW_GAP) + 1.0;
                        let picture = rect(left, top, PICTURE_W as f32, PICTURE_H as f32);
                        if row.clickable && painter.hovered.as_ref() == Some(&row.id) {
                            if let Ok(brush) = plain.CreateSolidColorBrush(&color(0xff_ff_ff, 0.08), None) {
                                let hover = D2D1_ROUNDED_RECT { rect: picture, radiusX: 6.0, radiusY: 6.0 };
                                plain.FillRoundedRectangle(&hover, &brush);
                            }
                        }
                        if let Some(art) = &row.art {
                            draw_art(plain, art, &picture);
                        }
                        painter.shown.push((row.clone(), picture));

                        // The app's battery, coloured up to the level and grey above it.
                        let bx = left + PICTURE_W as f32 + GAP;
                        let by = top + (PICTURE_H as f32 - BATTERY_H) / 2.0;
                        let icon = rect(bx - 4.0, by - 12.0, BATTERY_ICON as f32, BATTERY_ICON as f32);
                        plain.PushAxisAlignedClip(&rect(bx, by, BATTERY_W, BATTERY_H), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        draw_art(plain, &batteries.empty, &icon);
                        if let (Some(fill), Some(level)) = (batteries.fill(row.tone), row.level) {
                            let shown_level =
                                if row.charging { hud_art::charge_frame(level, painter.step).0 } else { level };
                            let reach = BATTERY_ICON as f32 * hud_art::fill_fraction(shown_level);
                            plain.PushAxisAlignedClip(
                                &rect(icon.left, icon.top, reach, BATTERY_ICON as f32),
                                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            draw_art(plain, fill, &icon);
                            plain.PopAxisAlignedClip();
                            // A bright edge makes the climb easy to see.
                            if row.charging && shown_level < 100 {
                                if let Ok(brush) = plain.CreateSolidColorBrush(&color(0xff_ff_ff, 0.9), None) {
                                    plain.FillRectangle(&rect(icon.left + reach - 1.5, icon.top + 16.0, 1.5, 14.0), &brush);
                                }
                            }
                        }
                        if row.charging {
                            painter.charging = true;
                            let lit = hud_art::charge_frame(0, painter.step).1;
                            draw_art(plain, if lit { &batteries.bolt_lit } else { &batteries.bolt_dark }, &icon);
                        }
                        plain.PopAxisAlignedClip();

                        if let Some((layout, _, h)) = text {
                            let mut tint = row.tone.color();
                            if light {
                                // The web HUD's brightness(0.62) on a light background.
                                let dim = |c: u32| ((c as f32) * 0.62) as u32;
                                tint = (dim((tint >> 16) & 255) << 16) | (dim((tint >> 8) & 255) << 8) | dim(tint & 255);
                            }
                            if let Ok(brush) = plain.CreateSolidColorBrush(&color(tint, 1.0), None) {
                                let at = windows_numerics::Vector2 { X: bx + BATTERY_W + GAP, Y: top + (PICTURE_H as f32 - h) / 2.0 };
                                plain.DrawTextLayout(at, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                            }
                        }
                    }
                    let _ = target.EndDraw(None, None);
                }

                let mut at = RECT::default();
                let _ = GetWindowRect(window, &mut at);
                let size = SIZE { cx: px_w, cy: px_h };
                let origin = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    window,
                    Some(screen),
                    None,
                    Some(&size),
                    Some(memory),
                    Some(&origin),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(memory, old);
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(memory);
                ReleaseDC(None, screen);

                // Timers only while they have something to do.
                let cycling = view.cycle && view.rows.len() > 1;
                if cycling != painter.cycling {
                    painter.cycling = cycling;
                    if cycling {
                        SetTimer(Some(window), TIMER_CYCLE, CYCLE_MS, None);
                    } else {
                        let _ = KillTimer(Some(window), TIMER_CYCLE);
                    }
                }
                if painter.charging {
                    SetTimer(Some(window), TIMER_CHARGE, CHARGE_STEP_MS, None);
                } else {
                    let _ = KillTimer(Some(window), TIMER_CHARGE);
                    painter.step = 0;
                }
            });
        }
    }

    /// The row whose clickable picture is under a point in window pixels.
    fn picture_at(window: HWND, lparam: LPARAM, screen: bool) -> Option<String> {
        let (mut x, mut y) = ((lparam.0 & 0xffff) as i16 as f32, ((lparam.0 >> 16) & 0xffff) as i16 as f32);
        // SAFETY: reading the window's own rectangle and DPI.
        unsafe {
            if screen {
                let mut at = RECT::default();
                let _ = GetWindowRect(window, &mut at);
                x -= at.left as f32;
                y -= at.top as f32;
            }
            let scale = GetDpiForWindow(window).max(96) as f32 / 96.0;
            let (x, y) = (x / scale, y / scale);
            PAINTER.with(|cell| {
                // Not while a paint holds it: Windows can ask mid-paint.
                let cell = cell.try_borrow().ok()?;
                cell.as_ref()?.shown.iter().find_map(|(row, place)| {
                    (row.clickable && x >= place.left && x < place.right && y >= place.top && y < place.bottom)
                        .then(|| row.id.clone())
                })
            })
        }
    }

    fn set_hover(window: HWND, hovered: Option<String>) {
        let changed = PAINTER.with(|cell| {
            let Ok(mut cell) = cell.try_borrow_mut() else { return false };
            let Some(painter) = cell.as_mut() else { return false };
            let changed = painter.hovered != hovered;
            painter.hovered = hovered;
            changed
        });
        if changed {
            paint(window);
        }
    }

    unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match message {
            WM_NCHITTEST => {
                if picture_at(window, lparam, true).is_some() {
                    LRESULT(HTCLIENT as isize)
                } else {
                    LRESULT(HTCAPTION as isize)
                }
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_SETCURSOR => {
                // SAFETY: a system cursor; the hand over a clickable picture.
                unsafe {
                    let over = (lparam.0 & 0xffff) as u32 == HTCLIENT;
                    if let Ok(cursor) = LoadCursorW(None, if over { IDC_HAND } else { IDC_SIZEALL }) {
                        SetCursor(Some(cursor));
                    }
                }
                LRESULT(1)
            }
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window,
                    dwHoverTime: 0,
                };
                // SAFETY: asks for WM_MOUSELEAVE on this window.
                let _ = unsafe { TrackMouseEvent(&mut track) };
                set_hover(window, picture_at(window, lparam, false));
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                set_hover(window, None);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if let Some(id) = picture_at(window, lparam, false) {
                    hud::open_settings(id);
                }
                LRESULT(0)
            }
            WM_MOVE => {
                let mut at = RECT::default();
                // SAFETY: the window's own rectangle.
                let _ = unsafe { GetWindowRect(window, &mut at) };
                hud::moved(PhysicalPosition::new(at.left, at.top));
                LRESULT(0)
            }
            WM_DPICHANGED => {
                // SAFETY: Windows passes the suggested rectangle in lparam.
                unsafe {
                    let suggested = &*(lparam.0 as *const RECT);
                    let _ = SetWindowPos(
                        window,
                        None,
                        suggested.left,
                        suggested.top,
                        0,
                        0,
                        SWP_NOZORDER | SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE,
                    );
                }
                paint(window);
                LRESULT(0)
            }
            WM_TIMER => {
                PAINTER.with(|cell| {
                    if let Some(painter) = cell.try_borrow_mut().ok().as_mut().and_then(|cell| cell.as_mut()) {
                        match wparam.0 {
                            TIMER_CYCLE => painter.turn = painter.turn.wrapping_add(1),
                            TIMER_CHARGE => painter.step = painter.step.wrapping_add(1),
                            _ => {}
                        }
                    }
                });
                paint(window);
                LRESULT(0)
            }
            WM_REDRAW => {
                paint(window);
                LRESULT(0)
            }
            WM_CLOSE => {
                // SAFETY: the window's own thread destroys it.
                let _ = unsafe { DestroyWindow(window) };
                LRESULT(0)
            }
            WM_DESTROY => {
                // Unless it was given up already, and maybe opened anew.
                let mut now = HWND_NOW.locked();
                if window_in(*now) == Some(window) {
                    *now = CLOSED;
                }
                drop(now);
                // SAFETY: ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            // SAFETY: everything else gets the default handling.
            _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn every_level_fits_the_room_kept_for_it() {
            // SAFETY: a DirectWrite factory of the test's own.
            let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
            let format = font(&factory, DWRITE_FONT_WEIGHT_EXTRA_BOLD).unwrap();
            let width = |text: &str| layout(&factory, text, &format).unwrap().1;
            let room = width(WIDEST_LEVEL);
            for text in (0..=100).flat_map(|level| [format!("{level}%"), format!("~{level}%")]).chain(["—".into()]) {
                assert!(width(&text) <= room, "{text} is wider than {WIDEST_LEVEL}");
            }
        }

        #[test]
        fn only_a_window_that_is_there_is_posted_to() {
            let mut state = CLOSED;
            assert!(claim(&mut state));
            assert!(!claim(&mut state), "two quick calls open one window");
            assert!(window_in(state).is_none(), "-1 reaches every window on the desktop");
            // Switched off before the window was there: nobody is told to close.
            assert!(release(&mut state).is_none());
            assert!(window_in(state).is_none());
            assert!(!publish(&mut state, 77));
            assert_eq!(state, CLOSED);
            // Off and on again meanwhile: the thread that is there goes on.
            assert!(claim(&mut state));
            assert!(release(&mut state).is_none());
            assert!(!claim(&mut state));
            assert!(publish(&mut state, 77));
            let window = window_in(state);
            assert!(window.is_some());
            // Closed once, and free to open again before the old one is gone.
            assert_eq!(release(&mut state), window);
            assert!(release(&mut state).is_none());
            assert!(claim(&mut state));
        }
    }
}

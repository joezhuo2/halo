use crate::app::Halo;
use crate::command::Command;
use crate::ui;
use eframe::egui;
use std::path::Path;
use std::time::Duration;

const PACE: Duration = Duration::from_millis(17);
const HEAVY: Duration = Duration::from_millis(3);

pub const FLAG: &str = "--new-window";

static SECONDARY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn secondary() -> bool {
    SECONDARY.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_secondary(on: bool) {
    SECONDARY.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(windows)]
static HIDDEN: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(vec![]);
#[cfg(windows)]
static CONCEALED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(windows)]
static COVERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
pub fn uncover() {
    COVERED.store(false, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(windows))]
pub fn uncover() {}

#[cfg(windows)]
pub fn rest(on: bool) {
    use std::sync::atomic::{AtomicU32, Ordering};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessHeap() -> isize;
        fn HeapCompact(heap: isize, flags: u32) -> usize;
        fn GetCurrentProcess() -> isize;
        fn SetProcessWorkingSetSize(process: isize, min: usize, max: usize) -> i32;
    }
    static TURN: AtomicU32 = AtomicU32::new(0);
    let turn = TURN.fetch_add(1, Ordering::Relaxed) + 1;
    if on {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(10));
            if TURN.load(Ordering::Relaxed) == turn {
                unsafe {
                    HeapCompact(GetProcessHeap(), 0);
                    SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
                }
            }
        });
    }
}

#[cfg(not(windows))]
pub fn rest(_on: bool) {}

pub fn spare(since: Duration, events: &[egui::Event], cost: Duration) -> Option<Duration> {
    let idle = events.iter().all(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_) | egui::Event::PointerGone));
    if !idle || cost >= HEAVY || since >= PACE {
        return None;
    }
    let (period, next) = refresh()?;
    until_beat(since, period, next)
}

fn until_beat(since: Duration, period: Duration, next: Duration) -> Option<Duration> {
    let skip = (PACE.as_nanos() / period.as_nanos().max(1)) as u32;
    if skip < 2 {
        return None;
    }
    let left = (period * skip - period / 2).checked_sub(since)?;
    let more = left.saturating_sub(next).as_nanos().div_ceil(period.as_nanos()) as u32;
    Some(next + period * more)
}

#[cfg(windows)]
fn refresh() -> Option<(Duration, Duration)> {
    #[repr(C, packed)]
    struct Timing {
        size: u32,
        rate: [u32; 2],
        period: i64,
        compose: [u32; 2],
        vblank: i64,
        rest: [u8; 256],
    }
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetCompositionTimingInfo(hwnd: isize, info: *mut Timing) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(count: *mut i64) -> i32;
        fn QueryPerformanceFrequency(count: *mut i64) -> i32;
    }
    let mut info = Timing { size: size_of::<Timing>() as u32, rate: [0; 2], period: 0, compose: [0; 2], vblank: 0, rest: [0; 256] };
    let (mut now, mut second) = (0, 0);
    let ok = unsafe {
        DwmGetCompositionTimingInfo(0, &mut info) >= 0 && QueryPerformanceCounter(&mut now) != 0 && QueryPerformanceFrequency(&mut second) != 0
    };
    if !ok || info.period <= 0 || second <= 0 {
        return None;
    }
    let time = |ticks: i64| Duration::from_secs_f64(ticks as f64 / second as f64);
    Some((time(info.period), time(info.vblank.wrapping_sub(now).rem_euclid(info.period))))
}

#[cfg(not(windows))]
fn refresh() -> Option<(Duration, Duration)> {
    None
}

#[cfg(windows)]
pub fn wait_for_input(time: Duration) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateWaitableTimerExW(attributes: isize, name: *const u16, flags: u32, access: u32) -> isize;
        fn SetWaitableTimer(timer: isize, due: *const i64, period: i32, done: isize, arg: isize, resume: i32) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MsgWaitForMultipleObjectsEx(count: u32, handles: *const isize, ms: u32, wake: u32, flags: u32) -> u32;
    }
    const HIGH_RESOLUTION: u32 = 2;
    const TIMER_ALL_ACCESS: u32 = 0x1F0003;
    const KEY_BUTTON_TOUCH_POINTER: u32 = 0x1 | 0x4 | 0x800 | 0x1000;
    const INPUT_AVAILABLE: u32 = 4;
    static TIMER: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    unsafe {
        let timer = *TIMER.get_or_init(|| CreateWaitableTimerExW(0, std::ptr::null(), HIGH_RESOLUTION, TIMER_ALL_ACCESS));
        let due = -((time.as_nanos() / 100) as i64);
        if timer != 0 && SetWaitableTimer(timer, &due, 0, 0, 0, 0) != 0 {
            MsgWaitForMultipleObjectsEx(1, &timer, 50, KEY_BUTTON_TOUCH_POINTER, INPUT_AVAILABLE);
        }
    }
}

#[cfg(not(windows))]
pub fn wait_for_input(_time: Duration) {}

#[cfg(windows)]
pub fn drop_alt_codes(events: &mut Vec<egui::Event>) {
    use std::sync::atomic::{AtomicU16, Ordering};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowsHookExW(id: i32, hook: unsafe extern "system" fn(i32, usize, isize) -> isize, module: isize, thread: u32) -> isize;
        fn CallNextHookEx(hook: isize, code: i32, w: usize, l: isize) -> isize;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    #[repr(C)]
    struct Message {
        _hwnd: isize,
        id: u32,
        w: usize,
    }
    const GETMESSAGE: i32 = 3;
    const KEYDOWN: u32 = 0x100;
    const SYSKEYDOWN: u32 = 0x104;
    static HOOK: std::sync::Once = std::sync::Once::new();
    static NUMPAD: AtomicU16 = AtomicU16::new(0);
    unsafe extern "system" fn hook(code: i32, w: usize, l: isize) -> isize {
        if code >= 0 {
            let message = unsafe { &*(l as *const Message) };
            if matches!(message.id, KEYDOWN | SYSKEYDOWN) {
                let held = NUMPAD.load(Ordering::Relaxed);
                let held = match message.w {
                    key @ 0x30..=0x39 => held & !(1 << (key - 0x30)),
                    key @ 0x60..=0x69 => held | 1 << (key - 0x60),
                    _ => held,
                };
                NUMPAD.store(held, Ordering::Relaxed);
            }
        }
        unsafe { CallNextHookEx(0, code, w, l) }
    }
    HOOK.call_once(|| {
        unsafe { SetWindowsHookExW(GETMESSAGE, hook, 0, GetCurrentThreadId()) };
    });
    without_alt_codes(events, NUMPAD.load(Ordering::Relaxed));
}

#[cfg(not(windows))]
pub fn drop_alt_codes(_events: &mut Vec<egui::Event>) {}

#[cfg(windows)]
fn without_alt_codes(events: &mut Vec<egui::Event>, numpad: u16) {
    use egui::Key::*;
    let digits = [Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9];
    events.retain(|event| match event {
        egui::Event::Key { key, modifiers, .. } if modifiers.alt && !modifiers.ctrl => !digits.iter().position(|d| d == key).is_some_and(|d| numpad >> d & 1 == 1),
        _ => true,
    });
}

#[cfg(windows)]
pub fn conceal(on: bool) {
    use std::sync::atomic::{AtomicIsize, Ordering};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowsHookExW(id: i32, hook: unsafe extern "system" fn(i32, usize, isize) -> isize, module: isize, thread: u32) -> isize;
        fn UnhookWindowsHookEx(hook: isize) -> i32;
        fn CallNextHookEx(hook: isize, code: i32, w: usize, l: isize) -> isize;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const i32, size: u32) -> i32;
    }
    #[repr(C)]
    struct Message {
        l: isize,
        w: usize,
        id: u32,
        hwnd: isize,
    }
    const CALLWNDPROC: i32 = 4;
    const NCCREATE: u32 = 0x81;
    const CLOAK: u32 = 13;
    static HOOK: AtomicIsize = AtomicIsize::new(0);
    static PENDING: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(vec![]);
    fn cloak(hwnd: isize, on: bool) -> bool {
        let on = on as i32;
        unsafe { DwmSetWindowAttribute(hwnd, CLOAK, &on, 4) >= 0 }
    }
    // winit shows a restored maximized window while creating it, and DWM rejects a cloak until the window has
    // been set up, so cloak each new top-level window on the first message DWM accepts it
    unsafe extern "system" fn hook(code: i32, w: usize, l: isize) -> isize {
        let message = unsafe { &*(l as *const Message) };
        let mut pending = PENDING.lock().unwrap();
        if message.id == NCCREATE && unsafe { *(message.l as *const isize).add(3) } == 0 {
            pending.push(message.hwnd);
        } else if let Some(i) = pending.iter().position(|h| *h == message.hwnd)
            && cloak(message.hwnd, true)
        {
            HIDDEN.lock().unwrap().push(pending.swap_remove(i));
        }
        unsafe { CallNextHookEx(0, code, w, l) }
    }
    CONCEALED.store(on, Ordering::Relaxed);
    if on {
        if HOOK.load(Ordering::Relaxed) == 0 {
            HOOK.store(unsafe { SetWindowsHookExW(CALLWNDPROC, hook, 0, GetCurrentThreadId()) }, Ordering::Relaxed);
        }
    } else {
        let hook = HOOK.swap(0, Ordering::Relaxed);
        if hook != 0 {
            unsafe { UnhookWindowsHookEx(hook) };
        }
        PENDING.lock().unwrap().clear();
        for hwnd in HIDDEN.lock().unwrap().drain(..) {
            cloak(hwnd, false);
        }
    }
}

#[cfg(not(windows))]
pub fn conceal(_on: bool) {}

#[cfg(windows)]
pub fn placeholder(color: egui::Color32) {
    use std::sync::atomic::Ordering;
    #[repr(C)]
    #[derive(Clone, Copy, Default, PartialEq)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct Class {
        style: u32,
        proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
        class_extra: i32,
        window_extra: i32,
        instance: isize,
        icon: isize,
        cursor: isize,
        background: isize,
        menu: *const u16,
        name: *const u16,
    }
    #[repr(C)]
    struct Monitor {
        size: u32,
        monitor: Rect,
        work: Rect,
        flags: u32,
    }
    #[repr(C)]
    struct Message {
        hwnd: isize,
        id: u32,
        w: usize,
        l: isize,
        time: u32,
        point: [i32; 2],
        private: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(class: *const Class) -> u16;
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, instance: isize, param: isize) -> isize;
        fn DefWindowProcW(hwnd: isize, id: u32, w: usize, l: isize) -> isize;
        fn DestroyWindow(hwnd: isize) -> i32;
        fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
        fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
        fn GetClassNameW(hwnd: isize, name: *mut u16, len: i32) -> i32;
        fn IsZoomed(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
        fn GetMonitorInfoW(monitor: isize, info: *mut Monitor) -> i32;
        fn PeekMessageW(message: *mut Message, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
        fn DispatchMessageW(message: *const Message) -> isize;
        fn LoadCursorW(instance: isize, name: usize) -> isize;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateSolidBrush(color: u32) -> isize;
    }
    const POPUP: u32 = 0x8000_0000;
    const TOOL_NO_ACTIVATE: u32 = 0x0800_0080;
    const NO_ACTIVATE: u32 = 0x10;
    const SHOW: u32 = 0x40;
    const NO_Z_ORDER: u32 = 0x4;
    const KEEP_FRAME: u32 = 0x3;
    const ARROW: usize = 32512;
    const STEADY: u32 = 15;
    fn frame(hwnd: isize) -> Option<Rect> {
        let mut rect = Rect::default();
        if unsafe { IsIconic(hwnd) != 0 || GetWindowRect(hwnd, &mut rect) == 0 } {
            return None;
        }
        if unsafe { IsZoomed(hwnd) } != 0 {
            let mut info = Monitor { size: size_of::<Monitor>() as u32, monitor: rect, work: rect, flags: 0 };
            if unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, 2), &mut info) } != 0 {
                rect = info.work;
            }
        }
        (rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
    }
    fn main_window(hwnd: isize) -> bool {
        let mut name = [0u16; 32];
        let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
        String::from_utf16_lossy(&name[..len]) == "Window Class"
    }
    let [r, g, b, _] = color.to_array();
    COVERED.store(true, Ordering::Relaxed);
    std::thread::spawn(move || unsafe {
        let name: Vec<u16> = "Halo Starting\0".encode_utf16().collect();
        let class = Class {
            style: 0,
            proc: DefWindowProcW,
            class_extra: 0,
            window_extra: 0,
            instance: 0,
            icon: 0,
            cursor: LoadCursorW(0, ARROW),
            background: CreateSolidBrush(r as u32 | (g as u32) << 8 | (b as u32) << 16),
            menu: std::ptr::null(),
            name: name.as_ptr(),
        };
        RegisterClassW(&class);
        let (mut shown, mut at, mut steady) = (0, Rect::default(), 0);
        while COVERED.load(Ordering::Relaxed) {
            let hidden = HIDDEN.lock().unwrap().clone();
            let target = hidden.iter().position(|hwnd| main_window(*hwnd));
            if let Some((index, rect)) = target.and_then(|index| Some((index, frame(hidden[index])?))) {
                steady = if rect == at { steady + 1 } else { 0 };
                at = rect;
                let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
                if shown == 0 && (index + 1 < hidden.len() || steady >= STEADY) {
                    shown = CreateWindowExW(TOOL_NO_ACTIVATE, name.as_ptr(), name.as_ptr(), POPUP, rect.left, rect.top, w, h, 0, 0, 0, 0);
                    SetWindowPos(shown, 0, 0, 0, 0, 0, NO_ACTIVATE | SHOW | KEEP_FRAME);
                } else if shown != 0 && steady == 0 {
                    SetWindowPos(shown, 0, rect.left, rect.top, w, h, NO_ACTIVATE | NO_Z_ORDER);
                }
            }
            let mut message = std::mem::zeroed::<Message>();
            while PeekMessageW(&mut message, 0, 0, 0, 1) != 0 {
                DispatchMessageW(&message);
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        if shown != 0 {
            DestroyWindow(shown);
        }
    });
}

#[cfg(not(windows))]
pub fn placeholder(_color: egui::Color32) {}

fn spawn(folder: Option<&Path>) {
    let started = crate::update::exe().and_then(|exe| {
        let mut command = std::process::Command::new(exe);
        command.arg(FLAG).args(folder);
        command.spawn()
    });
    if let Err(error) = started {
        ui::notify_error(format!("Halo could not open a new window: {error}"));
    }
}

impl Halo {
    pub(crate) fn window_command(&mut self, cmd: &Command) {
        match cmd {
            Command::NewWindow => spawn(None),
            Command::OpenFolderInNewWindow => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    spawn(Some(&folder));
                }
            }
            _ => spawn(self.session.folder.as_deref()),
        }
    }

    pub(crate) fn floating(&mut self, ctx: &egui::Context) {
        for (id, viewport, builder) in self.editors.floating() {
            ctx.show_viewport_immediate(viewport, builder, |ui, _| {
                if !self.page.keys.recording() {
                    self.global_shortcuts(ui.ctx());
                }
                self.editors.window_ui(ui, id, &self.theme, &self.settings, &self.git, &mut self.cmds);
            });
        }
        self.editors.close_empty_groups();
        for (view, at) in self.session.layout.detached.clone() {
            let size = at.map_or(egui::vec2(420.0, 560.0), |r| egui::vec2(r[2], r[3]));
            let mut builder = egui::ViewportBuilder::default().with_title(format!("{} - Halo", view.name())).with_inner_size(size).with_min_inner_size([240.0, 160.0]);
            if let Some(r) = at {
                builder = builder.with_position([r[0], r[1]]);
            }
            ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(("halo_view_window", view as u8)), builder, |ui, _| {
                if !self.page.keys.recording() {
                    self.global_shortcuts(ui.ctx());
                }
                let (close, outer, inner) = ui.input(|i| (i.viewport().close_requested(), i.viewport().outer_rect, i.viewport().inner_rect));
                if let (Some(outer), Some(inner)) = (outer, inner)
                    && let Some(d) = self.session.layout.detached.iter_mut().find(|d| d.0 == view)
                {
                    d.1 = Some([outer.min.x, outer.min.y, inner.width(), inner.height()]);
                }
                let fill = self.theme.panel;
                egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
                    let rect = ui.max_rect();
                    self.view_ui(ui, view, rect);
                });
                if close {
                    self.cmds.push(crate::command::Command::AttachView(view));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_heavy_frames_and_late_frames_do_not_wait() {
        let ms = Duration::from_millis;
        assert_eq!(spare(ms(2), &[egui::Event::Text("a".into())], ms(1)), None);
        assert_eq!(spare(ms(2), &[], ms(8)), None);
        assert_eq!(spare(ms(20), &[], ms(1)), None);
    }

    #[test]
    fn fast_displays_draw_on_every_nth_refresh() {
        let us = Duration::from_micros;
        assert_eq!(until_beat(us(3_000), us(16_667), us(13_000)), None);
        assert_eq!(until_beat(us(3_000), us(8_333), us(5_333)), Some(us(13_666)));
        assert_eq!(until_beat(us(8_433), us(8_333), us(8_233)), Some(us(8_233)));
        assert_eq!(until_beat(us(13_000), us(8_333), us(3_666)), None);
        assert_eq!(until_beat(us(1_000), us(4_166), us(3_166)), Some(us(15_664)));
    }

    #[cfg(windows)]
    #[test]
    fn alt_codes_on_the_numpad_are_not_shortcuts() {
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let all = [key(egui::Key::Num0, egui::Modifiers::ALT), key(egui::Key::Num2, egui::Modifiers::ALT), key(egui::Key::Num0, egui::Modifiers::NONE)];
        let left = |numpad| {
            let mut events = all.to_vec();
            without_alt_codes(&mut events, numpad);
            events
        };
        assert_eq!(left(0), all);
        assert_eq!(left(1), all[1..]);
        assert_eq!(left(0b101), all[2..]);
    }

    #[cfg(windows)]
    #[test]
    fn a_wait_ends_on_time() {
        let start = std::time::Instant::now();
        wait_for_input(Duration::from_millis(8));
        assert!(start.elapsed() >= Duration::from_millis(7) && start.elapsed() < Duration::from_millis(500));
    }
}

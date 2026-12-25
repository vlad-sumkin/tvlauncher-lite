//! tvlauncher Lite: a lightweight Russian Android TV-style Home for rooted LG webOS TVs. GPL-3.0-or-later.
//!
//! Runs as LG's Home program (takeover.sh), so it is root and outside the app jail.
//! `LAUNCHER_ROOT=<dir>` runs it on a desktop against files from tools/pull-fixtures.sh.
mod app;
#[cfg(target_arch = "arm")]
mod compat;
mod data;
mod gfx;
mod icons;
mod jellyfin;
mod keyboard;
mod lampa;
mod library;
mod lifecycle;
mod login;
mod net;
mod sdl;
mod settings;
mod youtube;

use app::App;
use data::Luna;
use gfx::{Gfx, H, W};
use sdl::*;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::os::fd::AsRawFd;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::Ordering;

extern "C" fn log_line(_: *mut c_void, category: c_int, _: c_int, msg: *const c_char) {
    if category == LOG_CATEGORY_APPLICATION {
        eprintln!(
            "{} {}",
            unsafe { SDL_GetTicks() },
            unsafe { CStr::from_ptr(msg) }.to_string_lossy()
        );
    }
}

pub(crate) fn font(root: &str, name: &str, size: c_int) -> *mut Opaque {
    let path = format!("{root}/usr/share/fonts/{name}");
    let f = unsafe { TTF_OpenFont(cstr(&path).as_ptr(), size) };
    if f.is_null() {
        log(&format!("font {path}: {}", error()));
    }
    f
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let shot = (args.len() > 2 && args[1] == "--shot").then(|| args[2].clone());
    let root = std::env::var("LAUNCHER_ROOT").unwrap_or_default();
    let on_tv = root.is_empty();
    if on_tv {
        if let Ok(f) = std::fs::File::create("/tmp/tvlauncher.log") {
            unsafe {
                libc::dup2(f.as_raw_fd(), 2);
                libc::dup2(f.as_raw_fd(), 1)
            };
        }
        if std::env::var_os("APPID").is_none() {
            std::env::set_var("APPID", "com.webos.app.home");
        }
        std::env::set_var("SDL_WEBOS_ACCESS_POLICY_KEYS_BACK", "true");
        lifecycle::install_crash_counter();
    }
    unsafe { SDL_LogSetOutputFunction(log_line, std::ptr::null_mut()) };
    log(&format!("tvlauncher start: {}", args.get(1).map_or("", String::as_str)));
    // The app manager preloads Home hidden in the background (after a boot, say). A window now would cover the input the TV
    // started on; a real launch kills this process and starts a new one.
    if on_tv && args.get(1).is_some_and(|a| a.contains("\"reason\":\"preload\"")) {
        log("preload: no window until the app manager launches Home for real");
        loop {
            std::thread::park();
        }
    }
    let Some((win, ren)) = start(&root, shot.is_some()) else {
        if on_tv {
            lifecycle::note_failed_start();
        }
        return ExitCode::FAILURE;
    };

    let g = Gfx::new(&root, ren, |name, size| font(&root, name, size));
    let wake = unsafe { SDL_RegisterEvents(1) };

    if on_tv {
        lifecycle::watch_home(wake);
    }
    if on_tv && std::path::Path::new(&format!("{}/register", data::DIR)).exists() {
        lifecycle::register(wake);
    }
    let mut app = App::new(Rc::new(g), Luna { root }, win, wake);

    if let Some(file) = shot {
        let settle = |app: &mut App| {
            for _ in 0..3000 {
                let mut e = Event::new(0);
                while unsafe { SDL_PollEvent(&mut e) } != 0 {}
                app.frame(1.0 / 60.0);
                if !app.animating && !app.busy() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        settle(&mut app);
        for k in args.get(3).map_or("", String::as_str).chars() {
            app.handle(&key_event(k));
            if k == 'O' {
                let mut up = key_event(k);
                up.0[0..4].copy_from_slice(&KEYUP.to_ne_bytes());
                app.handle(&up);
            }
            settle(&mut app);
        }
        return save_bmp(ren, &file);
    }

    // First frame immediately, then zero-CPU idle loop that only redraws on input, wake events, animation or timers.
    let mut last = unsafe { SDL_GetTicks() };
    app.frame(0.0);
    unsafe { SDL_RenderPresent(ren) };
    loop {
        let mut e = Event::new(0);
        let mut any = unsafe {
            if app.animating {
                SDL_PollEvent(&mut e)
            } else {
                SDL_WaitEventTimeout(&mut e, app.idle_timeout_ms())
            }
        } != 0;
        let had_events = any;
        while any {
            if !app.handle(&e) {
                return ExitCode::SUCCESS;
            }
            any = unsafe { SDL_PollEvent(&mut e) } != 0;
        }
        let relaunched = lifecycle::RELAUNCH.swap(false, Ordering::SeqCst);
        if relaunched {
            app.relaunch();
        }
        if !app.suspended() && (had_events || relaunched || app.animating || app.needs_redraw()) {
            let now = unsafe { SDL_GetTicks() };
            app.frame((now.wrapping_sub(last) as f32 / 1000.0).min(0.1));
            last = now;
            unsafe { SDL_RenderPresent(ren) };
        } else {
            last = unsafe { SDL_GetTicks() };
        }
    }
}

pub(crate) fn start(root: &str, shot: bool) -> Option<(*mut Opaque, *mut Opaque)> {
    let on_tv = root.is_empty();
    unsafe {
        SDL_SetHint(c"SDL_RENDER_SCALE_QUALITY".as_ptr(), c"1".as_ptr());
        if SDL_Init(INIT_VIDEO) != 0 || TTF_Init() < 0 {
            log(&format!("init: {}", error()));
            return None;
        }
        IMG_Init(IMG_INIT_PNG | IMG_INIT_JPG);
    }
    let windowed = !on_tv && !shot;
    let flags = if on_tv {
        WINDOW_FULLSCREEN
    } else if windowed {
        WINDOW_RESIZABLE
    } else {
        0
    };
    let (ww, wh) = if windowed {
        (1280, 720)
    } else {
        (W as c_int, H as c_int)
    };
    let (win, ren) = unsafe {
        SDL_ShowCursor(0);
        let win = SDL_CreateWindow(c"tvlauncher".as_ptr(), 0, 0, ww, wh, flags);
        let vsync = if shot { 0 } else { RENDERER_PRESENTVSYNC };
        let ren = if win.is_null() {
            win
        } else {
            SDL_CreateRenderer(win, -1, RENDERER_ACCELERATED | vsync)
        };
        (win, ren)
    };
    if ren.is_null() {
        log(&format!("window: {}", error()));
        return None;
    }
    unsafe {
        let mut info: RendererInfo = std::mem::zeroed();
        SDL_GetRendererInfo(ren, &mut info);
        log(&format!("renderer {}", CStr::from_ptr(info.name).to_string_lossy()));
        SDL_RenderSetLogicalSize(ren, W as c_int, H as c_int);
        SDL_SetRenderDrawBlendMode(ren, BLENDMODE_BLEND);
    }
    Some((win, ren))
}

fn key_event(k: char) -> Event {
    let sym = match k {
        'R' => K_RIGHT,
        'L' => K_LEFT,
        'U' => K_UP,
        'D' => K_DOWN,
        'O' | 'H' => K_RETURN,
        'M' => K_M,
        'a'..='z' | '0'..='9' | ' ' | '.' | ':' | '/' | '@' => k as i32,
        _ => K_ESCAPE,
    };
    let mut e = Event::new(KEYDOWN);
    e.0[20..24].copy_from_slice(&sym.to_ne_bytes());
    e.0[24..28].copy_from_slice(&sym.to_ne_bytes());
    e
}

fn save_bmp(ren: *mut Opaque, file: &str) -> ExitCode {
    unsafe {
        let (mut w, mut h) = (0, 0);
        SDL_GetRendererOutputSize(ren, &mut w, &mut h);
        let s = Surf(SDL_CreateRGBSurfaceWithFormat(0, w, h, 32, PIXELFORMAT_ARGB8888));
        SDL_RenderReadPixels(ren, std::ptr::null(), PIXELFORMAT_ARGB8888, (*s.0).pixels, (*s.0).pitch);
        let out = SDL_RWFromFile(cstr(file).as_ptr(), c"wb".as_ptr());
        if SDL_SaveBMP_RW(s.0, out, 1) == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}

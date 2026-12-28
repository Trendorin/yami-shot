// yami-shot — скриншоты для Wayland: заморозить экран, выделить, разметить, скопировать, сохранить,
// прочитать текст или QR. Работает сам по себе, на любом композиторе с layer-shell и screencopy.
//
//   yami-shot [area|window|screen] [--delay СЕК]
//   yami-shot record [area|window|screen] [--gif]   запись; идёт запись — остановить
//   yami-shot ocr ФАЙЛ                 текст с картинки
//   yami-shot shot [-o ПАПКА] [--lang en]   снимки оверлея в PNG без Wayland

mod setup;
mod app;
mod cap;
mod cfg;
mod draw;
mod drop;
mod enc;
mod i18n;
mod mkv;
mod notify;
mod ocr;
mod panel;
mod rec;
mod recbar;
mod recui;
mod snap;
mod tess;
mod yuv;

use snap::Mode;
use std::path::PathBuf;
use yami_px::{font, gfx, icons, look, ui};

const HELP: &str = "yami-shot [area|window|screen] [--delay SECONDS]
yami-shot record [area|window|screen] [--mp4|--webm|--gif]   again: stop and save
yami-shot record stop|pause|cancel
yami-shot ocr FILE [--lang eng+rus]
yami-shot ocr --setup
yami-shot install|uninstall|deps
yami-shot shot [-o DIR] [--lang en] [--frame PNG]

settings: ~/.config/yami/shot.json, look: ~/.config/yami/style.json and style.shot.json";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(c) = yami_px::install::dispatch(&setup::SPEC, &args) {
        std::process::exit(c);
    }
    let mut mode = Mode::Area;
    let mut delay = 0;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--version" => return println!("yami-shot {}", env!("CARGO_PKG_VERSION")),
            "-h" | "--help" | "help" => return println!("{HELP}"),
            "shot" => std::process::exit(shot(&args[1..])),
            "record" => std::process::exit(record(&args[1..])),
            "ocr" => {
                i18n::set(&look::Look::load("shot").lang);
                std::process::exit(ocr::cli(&args[1..]));
            }
            "area" => mode = Mode::Area,
            "window" => mode = Mode::Window,
            "screen" => mode = Mode::Screen,
            "--delay" => delay = it.next().and_then(|d| d.parse().ok()).unwrap_or(0),
            other => {
                eprintln!("yami-shot: unknown argument: {other}\n{HELP}");
                std::process::exit(2);
            }
        }
    }
    let Some(lock) = take_lock("yami-shot.lock", libc::SIGTERM) else { return };
    let look = look::Look::load("shot");
    i18n::set(&look.lang);
    std::process::exit(app::run(mode, false, delay, look, cfg::Cfg::load(), lock));
}

/// `record`: идёт запись — та же команда её останавливает; нет — выбрать, что записать, или писать сразу
fn record(args: &[String]) -> i32 {
    const LOCK: &str = "yami-shot-rec.lock";
    let mut cfg = cfg::Cfg::load();
    let mut mode = Mode::Area;
    let mut at = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "area" => mode = Mode::Area,
            "window" => mode = Mode::Window,
            "screen" => mode = Mode::Screen,
            "--mp4" | "--webm" | "--gif" => cfg.rec_format = a[2..].into(),
            "--format" => cfg.rec_format = it.next().cloned().unwrap_or_default(),
            "--at" => {
                let out = it.next().cloned().unwrap_or_default();
                let n: Vec<i32> = it.by_ref().take(4).filter_map(|v| v.parse().ok()).collect();
                let [x, y, w, h] = n[..] else {
                    eprintln!("yami-shot: --at OUTPUT X Y W H");
                    return 2;
                };
                at = Some((out, gfx::R::new(x, y, w, h)));
            }
            "stop" | "pause" | "cancel" => {
                let sig = match a.as_str() {
                    "stop" => libc::SIGTERM,
                    "pause" => libc::SIGUSR1,
                    _ => libc::SIGUSR2,
                };
                // замок свободен — записи нет
                return i32::from(take_lock(LOCK, sig).is_some());
            }
            other => {
                eprintln!("yami-shot: unknown argument: {other}\n{HELP}");
                return 2;
            }
        }
    }
    let look = look::Look::load("shot");
    i18n::set(&look.lang);
    let Some(lock) = take_lock(LOCK, libc::SIGTERM) else { return 0 };
    if at.is_none() && mode == Mode::Screen {
        at = Some((String::new(), gfx::R::default()));
    }
    match at {
        Some((out, r)) => {
            let fmt = enc::Fmt::from_id(&cfg.rec_format);
            rec::run(&out, r, cfg, fmt, look, lock)
        }
        None => {
            drop(lock);
            let Some(lock) = take_lock("yami-shot.lock", libc::SIGTERM) else { return 0 };
            app::run(mode, true, 0, look, cfg, lock)
        }
    }
}

/// Один оверлей (и одна запись) на сеанс: повторное нажатие закрывает открытый. None — так и вышло, этому процессу
/// делать нечего; Some(None) — замка нет (нет XDG_RUNTIME_DIR), работаем без него
fn take_lock(name: &str, sig: i32) -> Option<Option<std::fs::File>> {
    use std::io::{Read, Seek, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return Some(None) };
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(PathBuf::from(dir).join(name)) else { return Some(None) };
    // SAFETY: flock на своём открытом файле; снимается при закрытии
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let mut s = String::new();
        let _ = f.read_to_string(&mut s);
        if let Ok(pid) = s.trim().parse::<i32>() {
            let same = pid > 1 && std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim() == "yami-shot");
            if same {
                // SAFETY: сигнал подтверждённому процессу yami-shot из своего файла замка
                unsafe { libc::kill(pid, sig) };
            }
        }
        return None;
    }
    let _ = f.set_len(0);
    let _ = f.rewind();
    let _ = write!(f, "{}", std::process::id());
    Some(Some(f))
}

/// offscreen: выбор области и разметка на нарисованном «рабочем столе»
fn shot(args: &[String]) -> i32 {
    let mut out = PathBuf::from("shots");
    let mut lang = String::new();
    let mut frame = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" => out = it.next().map(PathBuf::from).unwrap_or(out),
            "--lang" => lang = it.next().cloned().unwrap_or_default(),
            // настоящий кадр экрана под оверлеем (картинки для README)
            "--frame" => frame = it.next().and_then(|f| image::open(f).ok()).map(|i| i.to_rgb8()),
            _ => {}
        }
    }
    let (w, h) = frame.as_ref().map_or((1280, 720), |f| (f.width() as i32, f.height() as i32));
    let frame_px = frame.map(|f| f.pixels().map(|p| 0xff000000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect::<Vec<u32>>());
    let mut look = look::Look::load("shot");
    look.animations = false;
    if !lang.is_empty() {
        look.lang = lang.clone();
    }
    i18n::set(&look.lang);
    // русская надпись без перевода — ошибка на любом языке, кроме русского; `--fit`: надписи, которым тесно
    let audit = !matches!(yami_px::i18n::normalize(&lang), "ru" | "");
    i18n::audit(audit);
    yami_px::gfx::watch_text(args.iter().any(|a| a == "--fit"));
    let _ = std::fs::create_dir_all(&out);
    let mut fonts = font::Fonts::with(look.font("shot"));
    let mut ic = icons::Icons::new("");
    let t0 = std::time::Instant::now();
    let mut bad = 0;
    use panel::Pop;
    for (name, edit, pop, rec) in [("pick", false, Pop::None, ""), ("edit", true, Pop::None, ""), ("colors", true, Pop::Colors, ""), ("items", true, Pop::Items, ""), ("record-pick", false, Pop::None, "mp4"), ("record", true, Pop::None, "mp4"), ("record-gif", true, Pop::None, "gif"), ("record-narrow", true, Pop::None, "mp4")] {
        // узкий монитор: панель записи в две строки
        let (w, h) = if name == "record-narrow" { (480, 800) } else { (w, h) };
        let frame_px = frame_px.clone().filter(|_| name != "record-narrow");
        let mut sn = snap::Snap::mock(w, h, edit, &look.theme, frame_px);
        if !rec.is_empty() {
            (sn.tool, sn.ptr) = (snap::Tool::Select, None);
            sn.rec = Some(Box::new(recbar::Rec::with(&cfg::Cfg { rec_format: rec.into(), rec_sound: "system".into(), ..Default::default() }, 0.0, true)));
        }
        sn.pop = pop;
        if pop == Pop::Items {
            sn.hide = ["count", "qr"].map(String::from).to_vec();
        }
        let mut buf = vec![0u32; (w * h) as usize];
        let mut ui = ui::Ui { cv: gfx::Canvas::new(&mut buf, w, h), f: &mut fonts, ic: &mut ic, t: look.theme, zones: vec![], ptr: None, down: false, anim: false, blink: false, tr: i18n::tr };
        draw::draw(&mut ui, &sn, true, t0, "", w, h);
        drop(ui);
        let rgba: Vec<u8> = buf.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect();
        let f = out.join(format!("{name}.png"));
        if image::save_buffer(&f, &rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8).is_err() {
            bad += 1;
        }
        println!("{}", f.display());
        for p in yami_px::gfx::fit_report() {
            println!("  layout [{name}]: {p}");
            bad += 1;
        }
    }
    // пульт записи во всех состояниях и отсчёт — одной картинкой
    {
        let ((pw, ph), (cw, ch)) = (recui::PILL, recui::COUNT);
        let (w, h) = (pw + cw + 24, (ph * recui::BOARD as i32).max(ch) + 16);
        let mut all = vec![look.theme.bg.0 | 0xff000000; (w * h) as usize];
        // под отсчётом — рамка вокруг куска экрана
        let frame = recui::edges(gfx::R::new(pw + 26, ch + 30, cw - 20, h - ch - 50), w, h);
        for n in 0..=recui::BOARD + frame.len() {
            let (x, y, sw, sh) = match n.checked_sub(recui::BOARD + 1) {
                Some(i) => (frame[i].x, frame[i].y, frame[i].w, frame[i].h),
                None if n < recui::BOARD => (8, 8 + n as i32 * ph, pw, ph),
                None => (pw + 16, 8, cw, ch),
            };
            let mut buf = vec![0u32; (sw * sh) as usize];
            let mut ui = ui::Ui { cv: gfx::Canvas::new(&mut buf, sw, sh), f: &mut fonts, ic: &mut ic, t: look.theme, zones: vec![], ptr: None, down: false, anim: false, blink: false, tr: i18n::tr };
            if n < recui::BOARD {
                recui::board(&mut ui, n);
            } else if n == recui::BOARD {
                recui::count(&mut ui, 3, 4, 1.0, 0.3);
            } else {
                recui::edge(&mut ui, sw, sh, true);
            }
            drop(ui);
            for p in yami_px::gfx::fit_report().into_iter().filter(|p| !(recui::wet(n) && p.starts_with("past the edge"))) {
                println!("  layout [record-panel {n}]: {p}");
                bad += 1;
            }
            for (i, c) in buf.iter().enumerate() {
                let at = ((y + i as i32 / sw) * w + x + i as i32 % sw) as usize;
                let (a, d) = (c >> 24, all[at]);
                // буфер с умноженной альфой
                let f = |s: u32| ((c >> s & 255) + (d >> s & 255) * (255 - a) / 255).min(255) << s;
                all[at] = 0xff000000 | f(16) | f(8) | f(0);
            }
        }
        let rgba: Vec<u8> = all.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect();
        let f = out.join("record-panel.png");
        bad += i32::from(image::save_buffer(&f, &rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8).is_err());
        println!("{}", f.display());
    }
    let missed = i18n::take_missed();
    for m in &missed {
        eprintln!("no translation: {m}");
    }
    i32::from(bad > 0 || !missed.is_empty())
}

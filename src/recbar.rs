// Панель записи под выделением: капли с форматом, кадрами, звуком и большая капля «запись». Что выбрано —
// остаётся в shot.json, следующая запись начинается с одной клавиши. Тесно — капли встают в две строки.

use crate::draw::{Act, Ui};
use crate::drop;
use crate::enc::Fmt;
use std::time::Instant;
use yami_px::font::PX;
use yami_px::gfx::R;
use yami_px::ui::Cur;

/// режим записи: настройки на панели и есть ли чем писать звук
pub struct Rec {
    pub cfg: crate::cfg::Cfg,
    pub sound: bool,
    /// сколько длится движение, мс; 0 — без анимаций
    ms: f32,
    /// капли вырастают, когда режим включили
    born: Instant,
    /// откуда переезжает подсветка: формат, кадры, когда нажали
    from: (usize, usize, Instant),
}

impl Rec {
    pub fn new(cfg: &crate::cfg::Cfg, ms: f32) -> Rec {
        Rec::with(cfg, ms, yami_px::paths::find_exe("parec").is_some())
    }

    pub fn with(cfg: &crate::cfg::Cfg, ms: f32, sound: bool) -> Rec {
        let (f, n) = picked(cfg);
        Rec { cfg: cfg.clone(), sound, ms, born: Instant::now(), from: (f, n, Instant::now()) }
    }

    /// выбрали другое: подсветка поедет со старого места
    pub fn take(&mut self, cfg: &crate::cfg::Cfg) {
        let (f, n) = picked(&self.cfg);
        self.from = (f, n, Instant::now());
        self.cfg = cfg.clone();
    }

    fn since(&self, t: Instant, wait: f32) -> f32 {
        if self.ms <= 0.0 { 1.0 } else { ((t.elapsed().as_secs_f32() * 1000.0 - wait) / self.ms).clamp(0.0, 1.0) }
    }
}

/// какие по счёту формат и кадры выбраны; кадров не из списка нет ни у одной кнопки
fn picked(c: &crate::cfg::Cfg) -> (usize, usize) {
    let f = Fmt::from_id(&c.rec_format);
    let gif = f == Fmt::Gif;
    let now = if gif { c.gif_fps } else { c.rec_fps };
    (FMTS.iter().position(|x| x.1 == f).unwrap_or(0), rates(gif).iter().position(|x| x.1 == now).unwrap_or(usize::MAX))
}

const FMTS: [(&str, Fmt, &str); 3] = [("MP4", Fmt::Mp4, "r:mp4"), ("WebM", Fmt::Webm, "r:webm"), ("GIF", Fmt::Gif, "r:gif")];
/// капля: высота, поле до кнопок, щель между каплями
const H: i32 = 44;
const IN: i32 = 7;
const GAP: i32 = 8;
const BS: i32 = 30;
const FMT: i32 = 58;
const FPS: i32 = 38;
const EAR: i32 = 34;
/// ширины капель: формат, кадры, звук и курсор, запись, снимок и выход
const DROPS: [i32; 5] = [3 * FMT + 2 * IN, 3 * FPS + 2 * IN, 3 * EAR + 2 * IN, 134, 2 * EAR + 2 * IN];

/// кадры на выбор: гифке больше 25 не нужно, видео — меньше 15
fn rates(gif: bool) -> [(&'static str, u32, &'static str); 3] {
    if gif {
        [("10", 10, "r:10"), ("15", 15, "r:15"), ("25", 25, "r:25")]
    } else {
        [("15", 15, "r:15"), ("30", 30, "r:30"), ("60", 60, "r:60")]
    }
}

/// нажали кнопку панели: что поменять в настройках; false — кнопка не отсюда
pub fn click(cfg: &mut crate::cfg::Cfg, a: &str) -> bool {
    let (sys, mic) = ears(&cfg.rec_sound);
    let sound = |sys: bool, mic: bool| match (sys, mic) {
        (true, true) => "both",
        (true, false) => "system",
        (false, true) => "mic",
        _ => "off",
    };
    match a {
        "r:mp4" | "r:webm" | "r:gif" => cfg.rec_format = a[2..].into(),
        "r:sys" => cfg.rec_sound = sound(!sys, mic).into(),
        "r:mic" => cfg.rec_sound = sound(sys, !mic).into(),
        "r:cur" => cfg.rec_cursor = !cfg.rec_cursor,
        _ => {
            let Some(n) = a.strip_prefix("r:").and_then(|n| n.parse().ok()) else { return false };
            if Fmt::from_id(&cfg.rec_format) == Fmt::Gif {
                cfg.gif_fps = n;
            } else {
                cfg.rec_fps = n;
            }
        }
    }
    true
}

/// (система, микрофон)
fn ears(s: &str) -> (bool, bool) {
    (matches!(s, "system" | "both"), matches!(s, "mic" | "both"))
}

/// место панели: под выделением, над ним, внутри у нижнего края; одна строка или две
fn place(sel: R, w: i32, h: i32) -> (R, bool) {
    let wide = |l: &[i32]| l.iter().sum::<i32>() + (l.len() as i32 - 1) * GAP;
    let two = wide(&DROPS) > w - 12;
    let tw = if two { wide(&DROPS[..2]).max(wide(&DROPS[2..])) } else { wide(&DROPS) };
    let th = if two { 2 * H + GAP } else { H };
    let x = (sel.x + (sel.w - tw) / 2).clamp(6, (w - tw - 6).max(6));
    let mut y = sel.bottom() + 12;
    if y + th > h - 6 {
        y = sel.y - th - 36;
        if y < 6 {
            y = (sel.bottom() - th - 12).min(h - th - 10).max(6);
        }
    }
    (R::new(x, y, tw, th), two)
}

/// ряд равных кнопок в капле: подсветка выбранной переезжает от прежней
fn row(ui: &mut Ui, r: R, w: i32, l: &[(&str, &'static str)], on: usize, from: usize, k: f32) {
    let t = ui.t;
    let at = |i: usize| R::new(r.x + IN + i as i32 * w, r.y + IN, w, BS);
    if on < l.len() {
        let mut q = at(on);
        if k < 1.0 && from < l.len() {
            let x = at(from).x;
            q.x = x + ((q.x - x) as f32 * drop::ease(k)) as i32 / 2 * 2;
            ui.anim = true;
        }
        drop::core(ui, q, t.red);
        drop::deep(ui, q, t.blood);
    }
    for (i, (name, act)) in l.iter().enumerate() {
        drop::chip(ui, at(i), name, "", (i == on).then_some(t.on_accent), true, Act::Btn(act));
    }
}

pub fn draw(ui: &mut Ui, rec: &Rec, sel: R, w: i32, h: i32) -> R {
    let t = ui.t;
    let c = &rec.cfg;
    let (r, two) = place(sel, w, h);
    ui.zone(r, Act::Btn("none"), Cur::Default);
    // места капель: строка или две, каждая по середине
    let mut spots = [R::default(); 5];
    let cut = if two { 2 } else { DROPS.len() };
    for (j, line) in [0..cut, cut..DROPS.len()].into_iter().enumerate().filter(|l| !l.1.is_empty()) {
        let l = &DROPS[line.clone()];
        let mut x = r.x + (r.w - l.iter().sum::<i32>() - (l.len() as i32 - 1) * GAP) / 2;
        for i in line {
            spots[i] = R::new(x, r.y + j as i32 * (H + GAP), DROPS[i], H);
            x += DROPS[i] + GAP;
        }
    }
    let gif = Fmt::from_id(&c.rec_format) == Fmt::Gif;
    let (fmt, fps) = picked(c);
    let slide = rec.since(rec.from.2, 0.0);
    for (i, r) in spots.into_iter().enumerate() {
        // капли набухают одна за другой, надписи появляются на готовых
        let k = rec.since(rec.born, i as f32 * rec.ms * 0.22);
        let go = i == 3;
        let hov = go && ui.hover(r);
        let fill = if !go { t.panel.alpha(0.98) } else if hov { t.red.lerp(t.ember, 0.45) } else { t.red };
        let line = if go { t.red.lerp(t.ember, 0.6) } else { t.border.lerp(t.red, 0.35) };
        if k < 1.0 {
            ui.anim = true;
            let q = drop::grow(r, drop::ease(k));
            if !q.empty() {
                drop::body(ui, q, fill, line, 0);
            }
            continue;
        }
        let d = i32::from(hov && ui.down) * 2;
        let q = R::new(r.x + d, r.y + d, r.w, r.h);
        drop::body(ui, q, fill, line, 4 - d);
        let ear = |i: i32| R::new(r.x + IN + i * EAR, r.y + IN, EAR, BS);
        match i {
            0 => row(ui, r, FMT, &FMTS.map(|x| (x.0, x.2)), fmt, rec.from.0, slide),
            1 => row(ui, r, FPS, &rates(gif).map(|x| (x.0, x.2)), fps, rec.from.1, slide),
            2 => {
                // гифка немая, без parec звука нет: кнопки видны, но не нажимаются
                let can = rec.sound && !gif;
                let (sys, mic) = ears(&c.rec_sound);
                for (i, (icon, off, on, can, act)) in [("speaker", "mute", sys, can, "r:sys"), ("mic", "mic", mic, can, "r:mic"), ("cursor", "cursor", c.rec_cursor, true, "r:cur")].into_iter().enumerate() {
                    let on = on && can;
                    let q = ear(i as i32);
                    drop::chip(ui, q, "", if on { icon } else { off }, on.then_some(t.ember), can, Act::Btn(act));
                    // включённое подчёркнуто огоньком
                    ui.cv.set(R::new(q.x + (q.w - 10) / 2, q.bottom() - 3, 10, 2), if on { t.red } else { t.border });
                }
            }
            3 => {
                drop::deep(ui, q, t.blood);
                let name = "запись";
                let tw = ui.w(PX, name).min(q.w - 40);
                let x = q.x + (q.w - tw - 24) / 2;
                let glow = if rec.ms > 0.0 { 0.5 - 0.5 * (rec.born.elapsed().as_secs_f32() * 3.0).cos() } else { 0.5 };
                drop::dot(ui, R::new(x, q.y + (q.h - 12) / 2, 12, 12), t.on_accent, glow);
                ui.text_in(PX, R::new(x + 24, q.y, q.right() - x - 28, q.h), name, t.on_accent);
                ui.zone(r, Act::Btn("rec:go"), Cur::Pointer);
            }
            _ => {
                drop::chip(ui, ear(0), "", "camera", None, true, Act::Btn("rec"));
                drop::chip(ui, ear(1), "", "close", None, true, Act::Btn("close"));
            }
        }
    }
    r
}

/// переключатель «запись» в верхней полосе и на панели снимка: красная точка
pub fn toggle(ui: &mut Ui, r: R, on: bool) {
    ui.button(r, "", "", yami_px::ui::Tone::Ghost, on, true, Act::Btn("rec"));
    let c = ui.t.red;
    drop::dot(ui, R::new(r.x + (r.w - 12) / 2, r.y + (r.h - 12) / 2, 12, 12), c, if on { 1.0 } else { 0.0 });
}

pub fn tip(a: &str) -> Option<&'static str> {
    Some(match a {
        "rec" => "снимок или запись · r",
        "rec:go" => "начать запись · enter",
        "r:mp4" => "видео: откроется везде",
        "r:webm" => "видео поменьше, для сайтов",
        "r:gif" => "гифка без звука",
        "r:10" | "r:15" | "r:25" | "r:30" | "r:60" => "кадров в секунду",
        "r:sys" => "звук системы",
        "r:mic" => "микрофон",
        "r:cur" => "курсор в кадре",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_fits_every_monitor() {
        for (w, h) in [(480, 800), (720, 1280), (800, 480), (1024, 600), (1280, 720), (1920, 1080), (3440, 1440), (3840, 2160)] {
            for s in [R::new(0, 0, w, h), R::new(w - 20, h - 20, 20, 20), R::new(0, 0, 20, 20), R::new(w / 4, h / 4, w / 2, h / 2)] {
                let (r, _) = place(s, w, h);
                assert_eq!(r.inter(&R::new(0, 0, w, h)), r, "{w}x{h} {s:?}");
            }
        }
    }

    #[test]
    fn a_click_changes_one_thing() {
        let mut c = crate::cfg::Cfg::default();
        assert!(click(&mut c, "r:sys") && c.rec_sound == "system");
        assert!(click(&mut c, "r:mic") && c.rec_sound == "both");
        assert!(click(&mut c, "r:sys") && c.rec_sound == "mic");
        assert!(click(&mut c, "r:60") && (c.rec_fps, c.gif_fps) == (60, 15));
        assert!(click(&mut c, "r:gif") && click(&mut c, "r:25") && (c.rec_fps, c.gif_fps) == (60, 25));
        assert!(!click(&mut c, "copy") && !click(&mut c, "r:junk"));
    }
}

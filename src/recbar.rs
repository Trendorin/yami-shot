// Панель записи под выделением: та же полоса, что у снимка, с форматом, кадрами, звуком и кнопкой «запись».
// Что выбрано — остаётся в shot.json, следующая запись начинается с одной клавиши. Тесно — кнопки в две строки.

use crate::draw::{Act, Ui};
use crate::enc::Fmt;
use std::time::Instant;
use yami_px::font::PX;
use yami_px::gfx::{BoxStyle, R};
use yami_px::ui::{Cur, Tone};

/// режим записи: настройки на панели и есть ли чем писать звук
pub struct Rec {
    pub cfg: crate::cfg::Cfg,
    pub sound: bool,
    /// сколько длится движение, мс; 0 — без анимаций
    ms: f32,
    /// полоса раскрывается, когда режим включили
    born: Instant,
}

impl Rec {
    pub fn new(cfg: &crate::cfg::Cfg, ms: f32) -> Rec {
        Rec::with(cfg, ms, yami_px::paths::find_exe("parec").is_some())
    }

    pub fn with(cfg: &crate::cfg::Cfg, ms: f32, sound: bool) -> Rec {
        Rec { cfg: cfg.clone(), sound, ms, born: Instant::now() }
    }

    pub fn take(&mut self, cfg: &crate::cfg::Cfg) {
        self.cfg = cfg.clone();
    }

    /// насколько полоса раскрыта: быстро в начале, мягко в конце
    fn open(&self) -> f32 {
        if self.ms <= 0.0 {
            return 1.0;
        }
        1.0 - (1.0 - (self.born.elapsed().as_secs_f32() * 1000.0 / self.ms).clamp(0.0, 1.0)).powi(3)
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
/// полоса как у панели снимка: высота, поле слева и справа, кнопка, щель между группами
const H: i32 = 44;
const IN: i32 = 8;
const BS: i32 = 30;
const SEP: i32 = 12;
const FMT: i32 = 52;
const FPS: i32 = 34;
/// ширины групп: формат, кадры, звук и курсор, запись, снимок и выход
const PARTS: [i32; 5] = [3 * (FMT + 2) - 2, 3 * (FPS + 2) - 2, 3 * (BS + 2) - 2, 112, 2 * (BS + 2) - 2];

/// ширина строки из таких групп
fn wide(l: &[i32]) -> i32 {
    l.iter().sum::<i32>() + (l.len() as i32 - 1) * SEP
}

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
    let two = wide(&PARTS) + 2 * IN > w - 12;
    let tw = 2 * IN + if two { wide(&PARTS[..2]).max(wide(&PARTS[2..])) } else { wide(&PARTS) };
    let th = if two { H + BS + 4 } else { H };
    let x = (sel.x + (sel.w - tw) / 2).clamp(6, (w - tw - 6).max(6));
    let mut y = sel.bottom() + 10;
    if y + th > h - 6 {
        y = sel.y - th - 34;
        if y < 6 {
            y = (sel.bottom() - th - 10).min(h - th - 10).max(6);
        }
    }
    (R::new(x, y, tw, th), two)
}

pub fn draw(ui: &mut Ui, rec: &Rec, sel: R, w: i32, h: i32) -> R {
    let t = ui.t;
    let c = &rec.cfg;
    let (r, two) = place(sel, w, h);
    ui.zone(r, Act::Btn("none"), Cur::Default);
    // раскрывается от середины целыми клетками
    let k = rec.open();
    let half = if k < 1.0 { ((r.w as f32 / 2.0 * k) as i32 / 4 * 4).max(H / 2) } else { r.w };
    let shown = R::new(r.x + r.w / 2 - half, r.y, 2 * half, r.h).inter(&r);
    ui.anim |= k < 1.0;
    ui.cv.pxbox(shown, &BoxStyle::new(t.panel.alpha(0.97), t.border.lerp(t.red, 0.5)).shadow(4));
    ui.cv.push_clip(if k < 1.0 { shown.inset(2) } else { r });
    let cut = if two { 2 } else { PARTS.len() };
    let mut spots = [R::default(); 5];
    for (j, line) in [0..cut, cut..PARTS.len()].into_iter().enumerate().filter(|l| !l.1.is_empty()) {
        let mut x = r.x + (r.w - wide(&PARTS[line.clone()])) / 2;
        for i in line.clone() {
            spots[i] = R::new(x, r.y + 7 + j as i32 * (BS + 4), PARTS[i], BS);
            x += PARTS[i] + SEP;
            if i + 1 < line.end {
                ui.cv.fill(R::new(x - SEP / 2, spots[i].y + 4, 1, BS - 8), t.border);
            }
        }
    }
    let at = |g: usize, i: usize, w: i32| R::new(spots[g].x + i as i32 * (w + 2), spots[g].y, w, BS);
    let gif = Fmt::from_id(&c.rec_format) == Fmt::Gif;
    let (fmt, fps) = picked(c);
    for (i, (name, _, act)) in FMTS.iter().enumerate() {
        ui.button(at(0, i, FMT), name, "", Tone::Ghost, i == fmt, true, Act::Btn(act));
    }
    for (i, (name, _, act)) in rates(gif).iter().enumerate() {
        ui.button(at(1, i, FPS), name, "", Tone::Ghost, i == fps, true, Act::Btn(act));
    }
    // гифка немая, без parec звука нет: кнопки видны, но не нажимаются
    let can = rec.sound && !gif;
    let (sys, mic) = ears(&c.rec_sound);
    for (i, (icon, on, can, act)) in [(if sys && can { "speaker" } else { "mute" }, sys, can, "r:sys"), ("mic", mic, can, "r:mic"), ("cursor", c.rec_cursor, true, "r:cur")].into_iter().enumerate() {
        ui.button(at(2, i, BS), "", icon, Tone::Ghost, on && can, can, Act::Btn(act));
    }
    let go = spots[3];
    ui.button(go, "", "", Tone::Primary, false, true, Act::Btn("rec:go"));
    let d = i32::from(ui.hover(go) && ui.down);
    let tw = ui.w(PX, "запись").min(go.w - 28);
    let x = go.x + (go.w - tw - 19) / 2 + d;
    crate::recui::dot(ui, R::new(x, go.y + (BS - 12) / 2 + d, 12, 12), t.on_accent);
    ui.text_in(PX, R::new(x + 19, go.y + d, go.right() - x - 22, BS), "запись", t.on_accent);
    ui.button(at(4, 0, BS), "", "camera", Tone::Ghost, false, true, Act::Btn("rec"));
    ui.button(at(4, 1, BS), "", "close", Tone::Ghost, false, true, Act::Btn("close"));
    ui.cv.pop_clip();
    r
}

/// переключатель «запись» в верхней полосе и на панели снимка: красная точка
pub fn toggle(ui: &mut Ui, r: R, on: bool) {
    ui.button(r, "", "", yami_px::ui::Tone::Ghost, on, true, Act::Btn("rec"));
    let c = if on { yami_px::theme::contrast_fg(ui.t.blood) } else { ui.t.red };
    crate::recui::dot(ui, R::new(r.x + (r.w - 12) / 2, r.y + (r.h - 12) / 2, 12, 12), c);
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

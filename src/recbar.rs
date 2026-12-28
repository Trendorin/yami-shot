// Панель записи под выделением: формат, кадры, звук, курсор и кнопка «запись». Что выбрано — остаётся
// в shot.json, следующая запись начинается с одной клавиши. Тесно — панель складывается в две строки.

use crate::draw::{Act, Ui};
use crate::enc::Fmt;
use yami_px::font::PX;
use yami_px::gfx::{BoxStyle, C, R};
use yami_px::ui::{Cur, Tone};

/// режим записи: настройки на панели и есть ли чем писать звук
pub struct Rec {
    pub cfg: crate::cfg::Cfg,
    pub sound: bool,
}

impl Rec {
    pub fn new(cfg: &crate::cfg::Cfg) -> Rec {
        Rec { cfg: cfg.clone(), sound: yami_px::paths::find_exe("parec").is_some() }
    }
}

const BS: i32 = 30;
const STEP: i32 = BS + 2;
const GAP: i32 = 10;
const FMT: i32 = 60;
const FPS: i32 = 36;
const GO: i32 = 116;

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
    let one = 16 + 3 * (FMT + 2) + GAP + 3 * (FPS + 2) + GAP + 3 * STEP + GAP + GO + 2 + 2 * STEP - 2;
    let two = one > w - 12;
    let tw = if two { 16 + 3 * (FMT + 2) + GAP + 3 * (FPS + 2) - 2 } else { one };
    let tw = tw.max(if two { 16 + 3 * STEP + GAP + GO + 2 + 2 * STEP - 2 } else { 0 });
    let th = if two { 44 + STEP + 2 } else { 44 };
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
    ui.cv.pxbox(r, &BoxStyle::new(t.panel.alpha(0.97), t.red).shadow(4));
    ui.zone(r, Act::Btn("none"), Cur::Default);
    let (mut bx, mut by) = (r.x + 8, r.y + 7);
    let line = |ui: &mut Ui, bx: &mut i32, by: i32| {
        ui.cv.fill(R::new(*bx + 3, by + 4, 1, BS - 8), t.border);
        *bx += GAP;
    };
    let fmt = Fmt::from_id(&c.rec_format);
    for (name, f, act) in [("MP4", Fmt::Mp4, "r:mp4"), ("WebM", Fmt::Webm, "r:webm"), ("GIF", Fmt::Gif, "r:gif")] {
        ui.button(R::new(bx, by, FMT, BS), name, "", Tone::Ghost, fmt == f, true, Act::Btn(act));
        bx += FMT + 2;
    }
    line(ui, &mut bx, by);
    let gif = fmt == Fmt::Gif;
    let now = if gif { c.gif_fps } else { c.rec_fps };
    for (name, n, act) in rates(gif) {
        ui.button(R::new(bx, by, FPS, BS), name, "", Tone::Ghost, n == now, true, Act::Btn(act));
        bx += FPS + 2;
    }
    if two {
        (bx, by) = (r.x + 8, by + STEP + 2);
    } else {
        line(ui, &mut bx, by);
    }
    // гифка немая, без parec звука нет: кнопки видны, но не нажимаются
    let can = rec.sound && !gif;
    let (sys, mic) = ears(&c.rec_sound);
    for (icon, off, on, can, act) in [("speaker", "mute", sys, can, "r:sys"), ("mic", "mic", mic, can, "r:mic"), ("cursor", "cursor", c.rec_cursor, true, "r:cur")] {
        ui.button(R::new(bx, by, BS, BS), "", if on && can { icon } else { off }, Tone::Ghost, on && can, can, Act::Btn(act));
        bx += STEP;
    }
    line(ui, &mut bx, by);
    // кнопка с точкой записи: рисуется как обычная, точка — своя
    let go = R::new(bx, by, GO, BS);
    ui.button(go, "", "", Tone::Primary, false, true, Act::Btn("rec:go"));
    let name = "запись";
    let tw = ui.w(PX, name);
    let x = go.x + (go.w - tw - 20) / 2;
    crate::recui::dot(ui, R::new(x, go.y + 9, 12, 12), t.on_accent);
    ui.text_in(PX, R::new(x + 20, go.y, go.right() - x - 22, go.h), name, t.on_accent);
    bx += GO + 2;
    ui.button(R::new(bx, by, BS, BS), "", "camera", Tone::Ghost, false, true, Act::Btn("rec"));
    ui.button(R::new(bx + STEP, by, BS, BS), "", "close", Tone::Ghost, false, true, Act::Btn("close"));
    r
}

/// переключатель «запись» в верхней полосе и на панели снимка: красная точка
pub fn toggle(ui: &mut Ui, r: R, on: bool) {
    ui.button(r, "", "", Tone::Ghost, on, true, Act::Btn("rec"));
    let c: C = ui.t.red;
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

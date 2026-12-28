// Вид записи: пульт с таймером, рамка вокруг области и отсчёт. Всё считается от размеров монитора и
// области и лежит снаружи неё — в кадр не попадает.

use crate::enc::Fmt;
use yami_px::font::{self, PX};
use yami_px::gfx::{BoxStyle, C, R};
use yami_px::ui::{Cur, Tone};

/// что нажали на пульте
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Block,
    Pause,
    Stop,
    /// выбросить запись: сначала вопрос, потом дело
    Drop,
    Keep,
    /// отсчёт: не ждать
    Now,
}

impl yami_px::ui::Action for Act {
    fn block() -> Self {
        Act::Block
    }
}

pub type Ui<'a, 'b> = yami_px::ui::Ui<'a, 'b, Act>;

#[derive(Clone, PartialEq, Debug)]
pub enum Stage {
    /// готовится кодировщик или идёт отсчёт
    Wait,
    Rec,
    Pause,
    /// файл дописывается: доля (< 0 — неизвестна)
    Save(f32),
    /// готово: длительность и размер
    Done(String),
}

/// всё, что видно на пульте
pub struct View {
    pub stage: Stage,
    pub secs: u64,
    /// полсекунды туда, полсекунды обратно: мигает точка, бежит шкала без доли
    pub beat: u64,
    /// спрашивает, выбросить ли запись
    pub ask: bool,
    pub fmt: Fmt,
}

/// место вокруг пульта под тень
pub const PAD: i32 = 6;
const W: i32 = 236;
const H: i32 = 42;
/// поверхность пульта
pub const PILL: (i32, i32) = (W + PAD * 2, H + PAD * 2);
/// поверхность отсчёта
pub const COUNT: (i32, i32) = (132, 148);
/// толщина полос рамки
const EDGE: i32 = 4;

/// полосы рамки вокруг области на мониторе w×h; те, что не помещаются, не рисуются
pub fn edges(a: R, w: i32, h: i32) -> Vec<R> {
    let e = EDGE;
    [R::new(a.x - e, a.y - e, a.w + 2 * e, e), R::new(a.x - e, a.bottom(), a.w + 2 * e, e), R::new(a.x - e, a.y, e, a.h), R::new(a.right(), a.y, e, a.h)]
        .into_iter()
        // длинная полоса у края монитора режется, а не пропадает
        .map(|r| r.inter(&R::new(0, 0, w, h)))
        .filter(|r| r.w.min(r.h) == e && r.w.max(r.h) > 0)
        .collect()
}

/// место пульта на мониторе с областью: под ней, над ней, справа, слева; None — снаружи места нет
pub fn pill_at(a: R, w: i32, h: i32) -> Option<(i32, i32)> {
    let (pw, ph) = PILL;
    if pw > w || ph > h {
        return None;
    }
    let gap = EDGE + 2;
    let x = (a.x + (a.w - pw) / 2).clamp(0, w - pw);
    let y = (a.y + (a.h - ph) / 2).clamp(0, h - ph);
    [(x, a.bottom() + gap), (x, a.y - gap - ph), (a.right() + gap, y), (a.x - gap - pw, y)].into_iter().find(|&(x, y)| x >= 0 && y >= 0 && x + pw <= w && y + ph <= h)
}

/// место пульта на другом мониторе: внизу посередине
pub fn pill_away(w: i32, h: i32) -> Option<(i32, i32)> {
    (PILL.0 <= w && PILL.1 <= h).then(|| ((w - PILL.0) / 2, (h - PILL.1 - 24).max(0)))
}

/// место отсчёта: середина области, но целиком на мониторе
pub fn count_at(a: R, w: i32, h: i32) -> (i32, i32) {
    let (cw, ch) = COUNT;
    ((a.x + (a.w - cw) / 2).clamp(0, (w - cw).max(0)), (a.y + (a.h - ch) / 2).clamp(0, (h - ch).max(0)))
}

pub fn time(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn bytes(n: u64) -> String {
    let (k, m) = (n as f64 / 1024.0, n as f64 / 1048576.0);
    if m >= 1024.0 {
        crate::tf!("{:.1} ГБ", "{:.1} GB", "{:.1} GB", m / 1024.0)
    } else if m >= 1.0 {
        crate::tf!("{:.1} МБ", "{:.1} MB", "{:.1} MB", m)
    } else {
        crate::tf!("{:.0} КБ", "{:.0} KB", "{:.0} KB", k.max(1.0))
    }
}

/// точка записи: клетками в пиксельном виде, круглая в гладком. Одна и та же на пульте и на панелях
pub fn dot<A: yami_px::ui::Action>(ui: &mut yami_px::ui::Ui<A>, r: R, c: C) {
    if yami_px::style::current().smooth {
        ui.cv.rounded(r, r.w / 2, c);
        return;
    }
    let n = (r.w / 6).max(1);
    ui.cv.fill(R::new(r.x + 2 * n, r.y, r.w - 4 * n, r.h), c);
    ui.cv.fill(R::new(r.x + n, r.y + n, r.w - 2 * n, r.h - 2 * n), c);
    ui.cv.fill(R::new(r.x, r.y + 2 * n, r.w, r.h - 4 * n), c);
    // блик в углу, как у остальных пиксельных значков
    ui.cv.fill(R::new(r.x + 2 * n, r.y + 2 * n, n, n), c.lerp_rgb(C(0xffffffff), 0.6));
}

/// пульт целиком; k — проявление (1 — виден весь)
pub fn pill(ui: &mut Ui, v: &View, k: f32) {
    let t = ui.t;
    let r = R::new(PAD, PAD, W, H);
    let hot = matches!(v.stage, Stage::Rec | Stage::Wait);
    let line = if v.ask || hot { t.red } else { t.border.lerp(t.red, 0.4) };
    ui.cv.pxbox(r, &BoxStyle::new(t.panel.alpha(0.98), line).shadow(3));
    ui.zone(r, Act::Block, Cur::Default);
    let by = r.y + 6;
    let b = |x: i32, w: i32| R::new(r.x + x, by, w, 30);
    let last = b(W - 38, 30);
    if v.ask {
        ui.text_in(PX, R::new(r.x + 14, r.y, 110, H), "удалить?", t.text);
        ui.button(b(130, 48), "", "trash", Tone::Danger, false, true, Act::Drop);
        ui.button(b(184, 44), "", "undo", Tone::Plain, false, true, Act::Keep);
    } else {
        let mark = R::new(r.x + 13, r.y + 15, 12, 12);
        match &v.stage {
            Stage::Wait | Stage::Rec | Stage::Pause => {
                let rec = v.stage == Stage::Rec;
                if v.stage == Stage::Pause {
                    ui.cv.icon("pause", mark.x - 1, mark.y - 1, 2, t.text_dim);
                } else {
                    dot(ui, mark, if rec && v.beat % 2 == 0 { t.red } else { t.red.lerp(t.panel, 0.55) });
                }
                ui.text_in(PX, R::new(r.x + 34, r.y, 76, H), &time(v.secs), if rec { t.text_hi } else { t.text_dim });
                let on = v.stage != Stage::Wait;
                ui.button(b(112, 30), "", if v.stage == Stage::Pause { "play" } else { "pause" }, Tone::Ghost, false, on, Act::Pause);
                ui.button(b(146, 48), "", "stop", Tone::Primary, false, on, Act::Stop);
                ui.button(last, "", "close", Tone::Ghost, false, true, Act::Drop);
            }
            Stage::Save(p) => {
                ui.text_in(PX, R::new(r.x + 14, r.y, 92, H), if v.fmt == Fmt::Gif { "делаю GIF" } else { "сохраняю" }, t.text);
                let g = R::new(r.x + 108, r.y + 16, 82, 10);
                let empty = t.surface;
                if *p >= 0.0 {
                    ui.cv.gauge(g, 10, *p, t.red, empty, 2);
                } else {
                    // доля неизвестна: по шкале бегает отрезок
                    ui.cv.gauge(g, 10, 0.0, t.red, empty, 2);
                    let step = v.beat % 8;
                    let at = if step > 4 { 8 - step } else { step } as i32;
                    ui.cv.fill(R::new(g.x + at * 16, g.y, 16, g.h), t.red);
                }
                ui.button(last, "", "close", Tone::Ghost, false, true, Act::Drop);
            }
            Stage::Done(s) => {
                ui.cv.icon("check", mark.x - 1, mark.y - 1, 2, t.ok);
                ui.text_in(PX, R::new(r.x + 34, r.y, W - 44, H), s, t.text_hi);
            }
        }
    }
    ui.cv.dissolve(k, 2);
}

/// полоса рамки: сплошная линия, у пиксельного вида — клетками; на паузе бледнеет
pub fn edge(ui: &mut Ui, w: i32, h: i32, live: bool) {
    let c = if live { ui.t.red } else { ui.t.text_faint };
    let r = R::new(0, 0, w, h).inset(1);
    let r = if w > h { R::new(0, r.y, w, r.h) } else { R::new(r.x, 0, r.w, h) };
    if yami_px::style::current().smooth {
        ui.cv.set(r, c);
        return;
    }
    let (n, step) = (w.max(h), 12);
    for at in (0..n).step_by(step) {
        let cell = if w > h { R::new(at, r.y, 8, r.h) } else { R::new(r.x, at, r.w, 8) };
        ui.cv.set(cell.inter(&r), c);
    }
}

/// отсчёт: цифра и шкала, сколько осталось; k — проявление новой цифры
pub fn count(ui: &mut Ui, left: u32, of: u32, k: f32) {
    let t = ui.t;
    let (w, h) = COUNT;
    let r = R::new(PAD, PAD, w - PAD * 2, h - PAD * 2);
    ui.cv.pxbox(r, &BoxStyle::new(t.panel.alpha(0.96), t.red).shadow(3));
    let face = font::px(80);
    let s = left.to_string();
    let d = R::new(r.x + 8, r.y + 8, r.w - 16, r.h - 40);
    ui.cv.text_center(ui.f, face, d, &s, t.text_hi);
    // проявляется только цифра: подложка под ней стоит
    if k < 1.0 {
        let pop = 1.0 - k;
        for y in (d.y..d.bottom()).step_by(8) {
            for x in (d.x..d.right()).step_by(8) {
                let th = (yami_px::gfx::BAYER[(y / 8 % 4) as usize][(x / 8 % 4) as usize] as f32 + 0.5) / 16.0;
                if th < pop {
                    ui.cv.set(R::new(x, y, 8, 8).inter(&d), t.panel);
                }
            }
        }
    }
    let of = of.max(1);
    ui.cv.gauge(R::new(r.x + 14, r.bottom() - 22, r.w - 28, 8), of.min(10) as i32, left as f32 / of as f32, t.red, t.surface, 3);
    ui.zone(r, Act::Now, Cur::Pointer);
}

/// снимок пульта на поверхность w×h для `shot`
pub fn board(ui: &mut Ui, n: usize) {
    let v = |stage, ask, fmt| View { stage, secs: 3723, beat: 0, ask, fmt };
    let done = format!("{} · {}", time(83), bytes(3_565_158));
    let all = [v(Stage::Wait, false, Fmt::Mp4), v(Stage::Rec, false, Fmt::Mp4), v(Stage::Pause, false, Fmt::Mp4), v(Stage::Rec, true, Fmt::Mp4), v(Stage::Save(0.42), false, Fmt::Gif), v(Stage::Save(-1.0), false, Fmt::Mp4), v(Stage::Done(done), false, Fmt::Mp4)];
    pill(ui, &all[n % all.len()], 1.0);
}
pub const BOARD: usize = 7;

#[cfg(test)]
mod tests {
    use super::*;

    const SCREENS: [(i32, i32); 8] = [(800, 480), (1024, 600), (1280, 720), (1366, 768), (1920, 1080), (3440, 1440), (3840, 2160), (720, 1280)];

    #[test]
    fn nothing_of_the_recorder_gets_into_the_picture() {
        for (w, h) in SCREENS {
            for a in [R::new(0, 0, w, h), R::new(0, 0, w / 2, h), R::new(w / 4, h / 4, w / 2, h / 2), R::new(0, h - 60, w, 60), R::new(w - 40, h - 40, 40, 40), R::new(10, 0, 16, 16), R::new(0, 3, w, h - 6)] {
                let scr = R::new(0, 0, w, h);
                for e in edges(a, w, h) {
                    assert!(e.inter(&a).empty(), "{e:?} is over {a:?}");
                    assert_eq!(e.inter(&scr), e);
                }
                if let Some((x, y)) = pill_at(a, w, h) {
                    let p = R::new(x, y, PILL.0, PILL.1);
                    assert!(p.inter(&a).empty(), "{p:?} is over {a:?}");
                    assert_eq!(p.inter(&scr), p);
                }
            }
        }
    }

    #[test]
    fn the_panel_finds_a_place_whenever_there_is_one() {
        for (w, h) in SCREENS {
            assert_eq!(pill_at(R::new(0, 0, w, h), w, h), None);
            assert!(pill_at(R::new(w / 4, h / 4, w / 2, h / 2), w, h).is_some());
            // область во всю высоту: пульт сбоку
            let (x, _) = pill_at(R::new(0, 0, w / 2, h), w, h).unwrap();
            assert!(x >= w / 2);
            let (x, y) = pill_away(w, h).unwrap();
            assert!(x >= 0 && y >= 0 && x + PILL.0 <= w && y + PILL.1 <= h);
            let (x, y) = count_at(R::new(w - 20, h - 20, 20, 20), w, h);
            assert!(x + COUNT.0 <= w && y + COUNT.1 <= h);
        }
    }

    #[test]
    fn the_frame_keeps_the_sides_that_fit() {
        assert_eq!(edges(R::new(100, 100, 300, 200), 1280, 720).len(), 4);
        assert_eq!(edges(R::new(0, 0, 1280, 720), 1280, 720).len(), 0);
        assert_eq!(edges(R::new(0, 0, 640, 720), 1280, 720).len(), 1);
    }

    #[test]
    fn time_and_size_read_naturally() {
        assert_eq!((time(5).as_str(), time(605).as_str(), time(3723).as_str()), ("0:05", "10:05", "1:02:03"));
        assert!(bytes(1).starts_with('1'));
    }
}

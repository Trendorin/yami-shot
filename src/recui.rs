// Вид записи: пульт с таймером, рамка вокруг области и отсчёт — та же полоса с кнопками, что у снимка. Всё
// считается от размеров монитора и области и лежит снаружи неё — в кадр не попадает.

use crate::enc::Fmt;
use yami_px::font::{self, PX};
use yami_px::gfx::{BoxStyle, BAYER, C, R};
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
    /// секунды для волны, пока файл пишется; None — анимации выключены
    pub time: Option<f32>,
}

/// место вокруг пульта под тень
pub const PAD: i32 = 6;
const W: i32 = 232;
const H: i32 = 44;
/// кнопка пульта
const BS: i32 = 30;
/// поверхность пульта
pub const PILL: (i32, i32) = (W + PAD * 2, H + PAD * 2);
/// поверхность отсчёта
pub const COUNT: (i32, i32) = (116, 116);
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

/// точка записи: круглая в гладком виде, клетками в пиксельном
pub fn dot<A: yami_px::ui::Action>(ui: &mut yami_px::ui::Ui<A>, r: R, c: C) {
    if ui.cv.style.smooth {
        return ui.cv.rounded(r, r.w / 2, c);
    }
    let n = (r.w / 6).max(1);
    ui.cv.set(R::new(r.x + n, r.y, r.w - 2 * n, r.h), c);
    ui.cv.set(R::new(r.x, r.y + n, r.w, r.h - 2 * n), c);
}

/// пульт целиком: k — проявление (1 — виден весь)
pub fn pill(ui: &mut Ui, v: &View, k: f32) {
    let t = ui.t;
    let r = R::new(PAD, PAD, W, H);
    let done = matches!(v.stage, Stage::Done(_)) && !v.ask;
    let line = if done { t.ok } else { t.border.lerp(t.red, 0.5) };
    ui.cv.pxbox(r, &BoxStyle::new(t.panel.alpha(0.98), line).shadow(3));
    ui.zone(r, Act::Block, Cur::Default);
    // кнопки справа налево: n-я с края
    let btn = |n: i32| R::new(r.right() - 7 - BS - n * (BS + 2), r.y + 7, BS, BS);
    let sep = |ui: &mut Ui, n: i32| ui.cv.fill(R::new(btn(n).x - 6, r.y + 11, 1, BS - 8), t.border);
    let left = r.x + 14;
    if v.ask {
        sep(ui, 1);
        ui.text_in(PX, R::new(left, r.y, btn(1).x - 8 - left, H), "удалить?", t.text_hi);
        ui.button(btn(1), "", "trash", Tone::Primary, false, true, Act::Drop);
        ui.button(btn(0), "", "undo", Tone::Ghost, false, true, Act::Keep);
        return ui.cv.dissolve(k, 2);
    }
    match &v.stage {
        Stage::Wait | Stage::Rec | Stage::Pause => {
            let (rec, pause) = (v.stage == Stage::Rec, v.stage == Stage::Pause);
            let mark = R::new(left, r.y + (H - 12) / 2, 12, 12);
            if pause {
                ui.cv.icon("pause", mark.x - 1, mark.y - 1, 2, t.text_dim);
            } else {
                // точка мигает шагами таймера: ради неё одной экран каждый кадр не тревожим
                dot(ui, mark, if rec && v.beat % 2 == 0 { t.red } else { t.red.lerp(t.panel, 0.55) });
            }
            ui.text_in(PX, R::new(left + 22, r.y, btn(2).x - 8 - left - 22, H), &time(v.secs), if rec { t.text_hi } else { t.text_dim });
            let on = v.stage != Stage::Wait;
            sep(ui, 2);
            ui.button(btn(2), "", if pause { "play" } else { "pause" }, Tone::Ghost, false, on, Act::Pause);
            ui.button(btn(1), "", "stop", if on { Tone::Primary } else { Tone::Ghost }, false, on, Act::Stop);
            ui.button(btn(0), "", "close", Tone::Ghost, false, true, Act::Drop);
        }
        Stage::Save(p) => {
            sep(ui, 0);
            let w = btn(0).x - 14 - left;
            let name = if v.fmt == Fmt::Gif { "делаю GIF" } else { "сохраняю" };
            ui.text_in(PX, R::new(left, r.y + 6, w, 18), name, t.text);
            if *p >= 0.0 {
                ui.text_right(PX, R::new(left, r.y + 6, w, 18), &format!("{}%", (p.min(1.0) * 100.0) as i32), t.red);
            }
            bar(ui, R::new(left, r.y + 28, w, 8), *p, v);
            ui.button(btn(0), "", "close", Tone::Ghost, false, true, Act::Drop);
        }
        Stage::Done(s) => {
            ui.cv.icon("check", left, r.y + (H - 14) / 2, 2, t.ok);
            ui.text_in(PX, R::new(left + 24, r.y, r.right() - left - 34, H), s, t.text_hi);
        }
    }
    ui.cv.dissolve(k, 2);
}

/// шкала сохранения клетками, как у громкости; доля неизвестна — по ней ходит огонёк в четыре клетки
fn bar(ui: &mut Ui, r: R, share: f32, v: &View) {
    const N: i32 = 16;
    let t = ui.t;
    if share >= 0.0 {
        return ui.cv.gauge(r, N, share, t.red, t.surface_hi, 2);
    }
    ui.cv.gauge(r, N, 0.0, t.red, t.surface_hi, 2);
    let far = N - 4;
    let step = v.time.map_or(v.beat as i32 * 2, |s| (s * 14.0) as i32).rem_euclid(2 * far);
    let at = if step > far { 2 * far - step } else { step };
    ui.anim |= v.time.is_some();
    let x = |i: i32| r.x + (r.w + 2) * i / N;
    ui.cv.push_clip(R::new(x(at), r.y, x(at + 4) - 2 - x(at), r.h));
    ui.cv.gauge(r, N, 1.0, t.red, t.surface_hi, 2);
    ui.cv.pop_clip();
}

/// полоса рамки: по краям уголки во всю толщину, между ними линия — у пиксельного вида клетками; на
/// паузе бледнеет
pub fn edge(ui: &mut Ui, w: i32, h: i32, live: bool) {
    let (line, corner) = if live { (ui.t.red, ui.t.ember) } else { (ui.t.text_faint, ui.t.text_dim) };
    let (n, wide) = (w.max(h), w > h);
    // кусок полосы вдоль неё: от и сколько, отступ поперёк
    let cell = |at: i32, len: i32, inset: i32| if wide { R::new(at, inset, len, h - 2 * inset) } else { R::new(inset, at, w - 2 * inset, len) };
    let arm = (n / 5).min(28) / 4 * 4;
    if ui.cv.style.smooth {
        ui.cv.set(cell(0, n, 1), line);
    } else {
        for at in (arm + 4..n - arm - 4).step_by(12) {
            ui.cv.set(cell(at, 8.min(n - arm - 4 - at), 1), line);
        }
    }
    for at in [0, n - arm] {
        ui.cv.set(cell(at, arm, 0), corner);
    }
}

/// отсчёт: цифра на плашке, под ней клетки секунд гаснут одна за другой; k — проявление новой цифры,
/// gone — доля прошедшей секунды
pub fn count(ui: &mut Ui, left: u32, of: u32, k: f32, gone: f32) {
    let t = ui.t;
    let (w, h) = COUNT;
    let r = R::new(PAD, PAD, w - PAD * 2, h - PAD * 2);
    ui.cv.pxbox(r, &BoxStyle::new(t.panel.alpha(0.97), t.border.lerp(t.red, 0.5)).shadow(4));
    let d = R::new(r.x + 12, r.y + 8, r.w - 24, r.h - 34);
    ui.cv.text_center(ui.f, font::px(if left > 9 { 48 } else { 64 }), d, &left.to_string(), t.text_hi);
    // проявляется только цифра: плашка под ней стоит
    if k < 1.0 {
        for y in (d.y..d.bottom()).step_by(4) {
            for x in (d.x..d.right()).step_by(4) {
                let th = (BAYER[(y / 4 % 4) as usize][(x / 4 % 4) as usize] as f32 + 0.5) / 16.0;
                if th < 1.0 - k {
                    ui.cv.set(R::new(x, y, 4, 4).inter(&d), t.panel);
                }
            }
        }
    }
    let share = (left as f32 - gone.clamp(0.0, 1.0)) / of.max(1) as f32;
    ui.cv.gauge(R::new(r.x + 12, r.bottom() - 20, r.w - 24, 8), of.clamp(1, 10) as i32, share, t.red, t.surface_hi, 2);
    ui.zone(r, Act::Now, Cur::Pointer);
}

/// снимок пульта на поверхность w×h для `shot`
pub fn board(ui: &mut Ui, n: usize) {
    let v = |stage, ask, fmt| View { stage, secs: 3723, beat: 0, ask, fmt, time: None };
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

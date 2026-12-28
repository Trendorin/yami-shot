// Вид записи: пульт с таймером, рамка вокруг области и отсчёт — те же капли, что на панели (drop.rs). Всё
// считается от размеров монитора и области и лежит снаружи неё — в кадр не попадает.

use crate::drop;
use crate::enc::Fmt;
use yami_px::font::{self, PX};
use yami_px::gfx::R;
use yami_px::ui::Cur;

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
const W: i32 = 258;
const H: i32 = 42;
/// щель между каплями пульта
const GAP: i32 = 4;
/// поверхность пульта
pub const PILL: (i32, i32) = (W + PAD * 2, H + PAD * 2);
/// поверхность отсчёта
pub const COUNT: (i32, i32) = (140, 140);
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

/// пульт целиком: k — проявление (1 — виден весь)
pub fn pill(ui: &mut Ui, v: &View, k: f32) {
    let t = ui.t;
    let r = R::new(PAD, PAD, W, H);
    ui.zone(r, Act::Block, Cur::Default);
    let back = t.panel.alpha(0.98);
    // капли слева направо, щели между ними прозрачны
    let part = |x: i32, w: i32| R::new(r.x + x, r.y, w, H);
    let last = part(W - 38, 38);
    let main = part(0, W - 38 - GAP);
    if v.ask {
        let q = part(0, 134);
        drop::body(ui, q, back, t.red, 3);
        ui.text_center(PX, q.inset(4), "удалить?", t.text_hi);
        drop::button(ui, part(134 + GAP, 66), "trash", Some(t.red), true, Act::Drop);
        drop::button(ui, part(W - 50, 50), "undo", None, true, Act::Keep);
        return ui.cv.dissolve(k, 2);
    }
    match &v.stage {
        Stage::Wait | Stage::Rec | Stage::Pause => {
            let (rec, pause) = (v.stage == Stage::Rec, v.stage == Stage::Pause);
            let q = part(0, 118);
            drop::body(ui, q, back, if pause { t.border } else { t.red }, 3);
            let mark = R::new(q.x + 16, q.y + (H - 12) / 2, 12, 12);
            if pause {
                ui.cv.icon("pause", mark.x - 1, mark.y - 1, 2, t.text_dim);
            } else {
                // точка дышит шагами таймера: ради неё одной экран каждый кадр не тревожим
                let on = rec && v.beat % 2 == 0;
                drop::dot(ui, mark, if on { t.red } else { t.red.lerp(t.panel, 0.4) }, if on { 1.0 } else { 0.0 });
            }
            ui.text_in(PX, R::new(q.x + 40, q.y, q.w - 46, H), &time(v.secs), if rec { t.text_hi } else { t.text_dim });
            let on = v.stage != Stage::Wait;
            drop::button(ui, part(118 + GAP, 40), if pause { "play" } else { "pause" }, None, on, Act::Pause);
            drop::button(ui, part(158 + 2 * GAP, 50), "stop", Some(t.red), on, Act::Stop);
            drop::button(ui, last, "close", None, true, Act::Drop);
        }
        Stage::Save(p) => {
            drop::body(ui, main, back, t.red, 3);
            // капля наполняется, надпись под жидкостью меняет цвет
            let wet = drop::liquid(ui, main, *p, v.time.unwrap_or(0.0), t.red);
            ui.anim |= v.time.is_some();
            let name = if v.fmt == Fmt::Gif { "делаю GIF" } else { "сохраняю" };
            let share = (*p >= 0.0).then(|| format!("{}%", (p.min(1.0) * 100.0) as i32));
            for (clip, c) in std::iter::once((main, t.text)).chain(wet.into_iter().map(|w| (w, t.on_accent))) {
                ui.cv.push_clip(clip);
                ui.text_in(PX, R::new(main.x + 16, main.y, 130, H), name, c);
                if let Some(s) = &share {
                    ui.text_right(PX, R::new(main.right() - 66, main.y, 50, H), s, c);
                }
                ui.cv.pop_clip();
            }
            drop::button(ui, last, "close", None, true, Act::Drop);
        }
        Stage::Done(s) => {
            drop::body(ui, r, back, t.ok, 3);
            let m = R::new(r.x + 10, r.y + 9, 24, H - 18);
            drop::core(ui, m, t.ok.alpha(0.22));
            ui.cv.icon("check", m.x + 5, m.y + (m.h - 14) / 2, 2, t.ok);
            ui.text_in(PX, R::new(m.right() + 12, r.y, r.right() - m.right() - 22, H), s, t.text_hi);
        }
    }
    ui.cv.dissolve(k, 2);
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

/// отсчёт: цифра в круге, кольцо вокруг тает; k — проявление новой цифры, gone — доля прошедшей секунды
pub fn count(ui: &mut Ui, left: u32, of: u32, k: f32, gone: f32) {
    let t = ui.t;
    let smooth = ui.cv.style.smooth;
    let (w, h) = COUNT;
    let r = R::new(PAD, PAD, w - PAD * 2, h - PAD * 2);
    let share = (left as f32 - gone.clamp(0.0, 1.0)) / of.max(1) as f32;
    // круг и кольцо одними и теми же клетками: крупными или в точку со сглаженным краем
    let step = if smooth { 1 } else { drop::CELL };
    let (mid, out) = (r.w as f32 / 2.0, r.w as f32 / 2.0 - 1.0);
    let soft = |d: f32| if smooth { (d + 0.5).clamp(0.0, 1.0) } else { f32::from(d > 0.0) };
    for y in (0..r.h).step_by(step as usize) {
        for x in (0..r.w).step_by(step as usize) {
            let (dx, dy) = (x as f32 + step as f32 / 2.0 - mid, y as f32 + step as f32 / 2.0 - mid);
            let far = dx.hypot(dy);
            let disc = soft(out - far);
            if disc <= 0.0 {
                continue;
            }
            let q = R::new(r.x + x, r.y + y, step, step);
            ui.cv.fill(q, t.panel.alpha(0.96 * disc));
            let ring = soft(out - 5.0 - far).min(soft(far - (out - 13.0)));
            if ring > 0.0 {
                // от верха по часовой стрелке
                let turn = (dx.atan2(-dy) / std::f32::consts::TAU).rem_euclid(1.0);
                let lit = turn < share;
                let c = if !lit { t.surface } else if share - turn < 0.04 && !smooth { t.ember } else { t.red };
                ui.cv.fill(q, c.alpha(ring));
            }
        }
    }
    let s = left.to_string();
    let d = r.inset(20);
    ui.cv.text_center(ui.f, font::px(if left > 9 { 48 } else { 64 }), d, &s, t.text_hi);
    // проявляется только цифра: подложка под ней стоит
    if k < 1.0 {
        for y in (d.y..d.bottom()).step_by(4) {
            for x in (d.x..d.right()).step_by(4) {
                let th = (yami_px::gfx::BAYER[(y / 4 % 4) as usize][(x / 4 % 4) as usize] as f32 + 0.5) / 16.0;
                let far = (x as f32 + 2.0 - r.x as f32 - mid).hypot(y as f32 + 2.0 - r.y as f32 - mid);
                if th < 1.0 - k && far < out - 15.0 {
                    ui.cv.set(R::new(x, y, 4, 4).inter(&d), t.panel);
                }
            }
        }
    }
    ui.zone(r, Act::Now, Cur::Pointer);
}

/// надпись под жидкостью рисуется кусками: край куска — не обрезанный текст
pub fn wet(n: usize) -> bool {
    n == 4 || n == 5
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

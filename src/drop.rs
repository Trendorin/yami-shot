// Капли: плашки и кнопки записи одной формы с полкой файлов шелла. В пиксельном виде — ступеньки целыми
// клетками, в гладком — скруглённые таблетки. Цвета только из темы.

use yami_px::font::PX;
use yami_px::gfx::{BoxStyle, BAYER, C, R};
use yami_px::style::Corners;
use yami_px::ui::{Action, Cur, Ui};

/// клетка ступенек
pub const CELL: i32 = 4;

/// капля: заливка и кайма
pub fn body<A: Action>(ui: &mut Ui<A>, r: R, fill: C, line: C, shadow: i32) {
    let st = BoxStyle::new(fill, line).shadow(shadow);
    if !ui.cv.style.smooth {
        return ui.cv.stepped(r, CELL, (r.h / 3).min(12), &st);
    }
    // стиль с прямыми углами остаётся с прямыми
    let was = ui.cv.style;
    if was.corners == Corners::Round {
        ui.cv.style.radius = (r.h / 2).clamp(0, 22) as u8;
    }
    ui.cv.pxbox(r, &st);
    ui.cv.style = was;
}

/// заливка внутри капли, без каймы: выбранное и то, что под курсором
pub fn core<A: Action>(ui: &mut Ui<A>, r: R, c: C) {
    if ui.cv.style.smooth {
        ui.cv.rounded(r, if ui.cv.style.corners == Corners::Round { r.h / 2 } else { 0 }, c);
    } else {
        ui.cv.stepped(r, 2, 6, &BoxStyle::new(c, C(0)));
    }
}

/// густота на дне цветной капли: клетки темнеют книзу
pub fn deep<A: Action>(ui: &mut Ui<A>, r: R, c: C) {
    if ui.cv.style.smooth {
        return;
    }
    let (n, top) = (5, r.bottom() - 2 - 5 * 2);
    for j in 0..n {
        // у нижних рядов срезанные углы шире
        let cut = if j >= n - 2 { 10 } else { 6 };
        for x in (r.x + cut..r.right() - cut).step_by(2) {
            let th = (BAYER[(j % 4) as usize][(x / 2 % 4) as usize] as f32 + 0.5) / 16.0;
            if th < (j + 1) as f32 / (n + 1) as f32 {
                ui.cv.fill(R::new(x, top + j * 2, 2.min(r.right() - cut - x), 2), c.alpha(0.55));
            }
        }
    }
}

/// растущая капля: k от 0 до 1, целыми клетками от середины
pub fn grow(r: R, k: f32) -> R {
    let f = |n: i32| if k >= 1.0 { n } else { ((n as f32 * k.max(0.0)) as i32 / (2 * CELL) * 2 * CELL).min(n) };
    let (w, h) = (f(r.w), f(r.h));
    R::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h)
}

/// быстро в начале, мягко в конце
pub fn ease(k: f32) -> f32 {
    1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(3)
}

/// кнопка внутри капли: выбранную подсвечивает тот, кто рисует ряд; tint — цвет включённой
pub fn chip<A: Action>(ui: &mut Ui<A>, r: R, text: &str, icon: &str, fg: Option<C>, can: bool, act: A) {
    let t = ui.t;
    let hov = can && ui.hover(r);
    if hov && fg.is_none() {
        core(ui, r, t.selection.alpha(0.6));
    }
    let d = i32::from(hov && ui.down);
    let c = if !can { t.text_faint } else { fg.unwrap_or(if hov { t.text_hi } else { t.text_dim }) };
    if !icon.is_empty() {
        ui.cv.icon(icon, r.x + (r.w - 14) / 2 + d, r.y + (r.h - 14) / 2 + d, 2, c);
    }
    if !text.is_empty() {
        ui.text_center(PX, R::new(r.x + d, r.y + d, r.w, r.h), text, c);
    }
    if can {
        ui.zone(r, act, Cur::Pointer);
    }
}

/// капля-кнопка: fill — цветная, без него обычная
pub fn button<A: Action>(ui: &mut Ui<A>, r: R, icon: &str, fill: Option<C>, can: bool, act: A) {
    let t = ui.t;
    let hov = can && ui.hover(r);
    let down = hov && ui.down;
    let d = i32::from(down);
    let q = R::new(r.x + d, r.y + d, r.w, r.h);
    let (back, line, fg) = match fill {
        Some(c) if can => {
            let c = if hov { c.lerp(t.ember, 0.45) } else { c };
            (c, c.lerp(t.ember, 0.6), yami_px::theme::contrast_fg(c))
        }
        _ => (t.panel.alpha(0.98), if hov { t.red } else { t.border }, if !can { t.text_faint } else if hov { t.text_hi } else { t.text_dim }),
    };
    body(ui, q, back, line, if down { 0 } else { 3 });
    if fill.is_some() && can {
        deep(ui, q, t.blood);
    }
    ui.cv.icon(icon, q.x + (q.w - 14) / 2, q.y + (q.h - 14) / 2, 2, fg);
    if can {
        ui.zone(r, act, Cur::Pointer);
    }
}

/// точка записи: клетками в пиксельном виде, круглая в гладком; glow — ореол вокруг, 0–1
pub fn dot<A: Action>(ui: &mut Ui<A>, r: R, c: C, glow: f32) {
    if ui.cv.style.smooth {
        if glow > 0.0 {
            ui.cv.rounded(r.inset(-4), r.w / 2 + 4, c.alpha(0.28 * glow));
        }
        return ui.cv.rounded(r, r.w / 2, c);
    }
    let n = (r.w / 6).max(1);
    if glow > 0.0 {
        // ореол через клетку, как растворение
        let q = r.inset(-2 * n);
        let (m, mid) = (q.w / n, q.w as f32 / n as f32 / 2.0);
        for j in 0..m {
            for i in 0..m {
                let far = (i as f32 + 0.5 - mid).hypot(j as f32 + 0.5 - mid);
                if (i + j) % 2 == 0 && far < mid && far > mid - 2.2 {
                    ui.cv.fill(R::new(q.x + i * n, q.y + j * n, n, n), c.alpha(0.7 * glow));
                }
            }
        }
    }
    ui.cv.fill(R::new(r.x + 2 * n, r.y, r.w - 4 * n, r.h), c);
    ui.cv.fill(R::new(r.x + n, r.y + n, r.w - 2 * n, r.h - 2 * n), c);
    ui.cv.fill(R::new(r.x, r.y + 2 * n, r.w, r.h - 4 * n), c);
    // блик в углу, как у остальных пиксельных значков
    ui.cv.fill(R::new(r.x + 2 * n, r.y + 2 * n, n, n), c.lerp_rgb(C(0xffffffff), 0.6));
}

/// жидкость в капле: налито share, край дышит; без доли туда-сюда ходит волна. time — секунды. Отдаёт
/// куски, где налито: надпись поверх них рисуется другим цветом
pub fn liquid<A: Action>(ui: &mut Ui<A>, r: R, share: f32, time: f32, c: C) -> Vec<R> {
    let smooth = ui.cv.style.smooth;
    let step = if smooth { 1 } else { CELL };
    let q = r.inset(step.max(3));
    let (from, to) = if share >= 0.0 {
        (0.0, q.w as f32 * share.min(1.0))
    } else {
        let w = q.w as f32 * 0.3;
        let at = (q.w as f32 - w) * (0.5 - 0.5 * (time * 2.4).cos());
        (at, at + w)
    };
    // у капли круглые бока или ступенька в углу: жидкость повторяет их, а не вылезает
    let side = |y: i32| match () {
        _ if !smooth => if y < step || y + 2 * step > q.h { step } else { 0 },
        _ if ui.cv.style.corners != Corners::Round => 0,
        _ => {
            let rad = q.h as f32 / 2.0;
            let d = y as f32 + 0.5 - rad;
            (rad - (rad * rad - d * d).max(0.0).sqrt()).round() as i32
        }
    };
    let mut wet: Vec<R> = vec![];
    for y in (0..q.h).step_by(step as usize) {
        let h = step.min(q.h - y);
        let wave = if share < 1.0 { (time * 5.0 + y as f32 * 0.35).sin() * 3.0 } else { 0.0 };
        let x0 = ((from + if share < 0.0 { wave } else { 0.0 }) as i32 / step * step).clamp(side(y), q.w);
        let x1 = ((to + wave) as i32 / step * step).clamp(0, q.w - side(y));
        if to <= 0.0 || x1 <= x0 {
            continue;
        }
        let n = R::new(q.x + x0, q.y + y, x1 - x0, h);
        match wet.last_mut() {
            Some(l) if (l.x, l.w, l.bottom()) == (n.x, n.w, n.y) => l.h += h,
            _ => wet.push(n),
        }
    }
    for l in &wet {
        ui.cv.fill(*l, c);
    }
    wet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_growing_drop_stays_inside_its_place() {
        let r = R::new(10, 20, 126, 46);
        for i in 0..=20 {
            let q = grow(r, ease(i as f32 / 20.0));
            assert_eq!(q.inter(&r), q);
        }
        assert_eq!((grow(r, 0.0).w, grow(r, 1.0)), (0, r));
    }
}

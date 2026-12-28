// Панель инструментов под выделением: какие пункты на ней — решает человек (кнопка ⚙, `hide` в shot.json),
// быстрые цвета, большая палитра (оттенки, серые, цвет с экрана) и подсказки.

use crate::draw::{Act, Ui};
use crate::snap::*;
use yami_px::font::PX;
use yami_px::gfx::{BoxStyle, C, R};
use yami_px::theme::Theme;
use yami_px::ui::{Cur, Tone};

/// пункт панели: ключ (`hide`), значок, имя
pub struct Item {
    pub key: &'static str,
    icon: &'static str,
    name: &'static str,
    act: &'static str,
}

const fn item(key: &'static str, icon: &'static str, name: &'static str, act: &'static str) -> Item {
    Item { key, icon, name, act }
}

/// всё, что можно убрать с панели; «выделение» и ⚙ остаются всегда. Порядок — как на панели
pub const ITEMS: &[Item] = &[
    item("pen", "pen", "перо", "t:pen"),
    item("rect", "rect", "рамка", "t:rect"),
    item("arrow", "arrow", "стрелка", "t:arrow"),
    item("marker", "marker", "маркер", "t:marker"),
    item("mosaic", "mosaic", "мозаика", "t:mosaic"),
    item("count", "count", "номерок", "t:count"),
    item("pick", "drop", "пипетка", "t:pick"),
    item("colors", "tile", "цвета", ""),
    item("sizes", "dots", "толщина", ""),
    item("undo", "left", "отмена", "undo"),
    item("ocr", "text", "текст", "ocr"),
    item("qr", "qr", "QR-код", "qr"),
    item("copy", "copy", "в буфер", "copy"),
    item("save", "down", "сохранить", "save"),
    item("saveas", "folder", "сохранить как", "saveas"),
    item("record", "", "запись", "rec"),
    item("close", "close", "закрыть", "close"),
];

/// что раскрыто над панелью
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Pop {
    #[default]
    None,
    Colors,
    Items,
}

/// быстрых цветов на панели
pub const QUICK: usize = 8;
const HUES: usize = 12;
/// насыщенность и яркость рядов палитры сверху вниз
const SHADES: [(f32, f32); 5] = [(0.32, 1.0), (0.62, 1.0), (0.88, 0.95), (0.92, 0.68), (0.9, 0.42)];

/// цвета панели, пока своих нет: акцент темы и те, что видно на любом снимке
pub fn defaults(t: &Theme) -> [C; QUICK] {
    [t.red, C::hex(0xffffff), C::hex(0x0b0909), C::hex(0xe5484d), t.warn, t.ok, C::hex(0x3a9fd0), C::hex(0xa855f7)]
}

/// свои цвета из настроек поверх обычных: негодная или пустая строка — цвет темы
pub fn quick(own: &[String], t: &Theme) -> [C; QUICK] {
    let mut all = defaults(t);
    for (c, s) in all.iter_mut().zip(own) {
        if let Some(v) = yami_px::theme::parse_hex(s) {
            *c = C::hex(v);
        }
    }
    all
}

fn hsv(h: f32, s: f32, v: f32) -> C {
    let f = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    C::from_f(f(5.0), f(3.0), f(1.0))
}

/// палитра: ряд серых и пять рядов по двенадцать оттенков
pub fn palette() -> Vec<C> {
    let greys = (0..HUES).map(|i| hsv(0.0, 0.0, 1.0 - i as f32 / (HUES - 1) as f32));
    greys.chain(SHADES.iter().flat_map(|(s, v)| (0..HUES).map(move |i| hsv(i as f32 / HUES as f32, *s, *v)))).collect()
}

/// цвет одной величины с заливкой: рамка видна и на белом, и на чёрном
fn swatch(ui: &mut Ui, r: R, c: C, on: bool, act: Act) {
    let t = ui.t;
    if on {
        ui.cv.outline(R::new(r.x - 3, r.y - 3, r.w + 6, r.h + 6), t.ember, 2);
    } else if ui.hover(r) {
        ui.cv.outline(R::new(r.x - 2, r.y - 2, r.w + 4, r.h + 4), t.text_dim, 1);
    }
    ui.cv.fill(r, c);
    ui.cv.outline(r, C::hex(0x0b0909), 1);
    ui.zone(r.inset(-2), act, Cur::Pointer);
}

const BS: i32 = 30;
const SW: i32 = 22;

/// пункты на панели по группам: инструменты | цвета | толщина | действия
fn groups(sn: &Snap) -> [Vec<&'static Item>; 4] {
    let mut g: [Vec<&'static Item>; 4] = Default::default();
    for it in ITEMS.iter().filter(|i| !sn.hide.iter().any(|h| h == i.key)) {
        match it.key {
            // распознать: текст (tesseract) и QR (zbarimg) — только если они есть
            "ocr" if !sn.ocr => {}
            "qr" if !sn.qr => {}
            "colors" => g[1].push(it),
            "sizes" => g[2].push(it),
            _ if it.act.starts_with("t:") => g[0].push(it),
            _ => g[3].push(it),
        }
    }
    g
}

pub fn draw(ui: &mut Ui, sn: &Snap, sel: R, w: i32, h: i32) {
    let t = ui.t;
    let [tools, colors, sizes, acts] = groups(sn);
    let step = BS + 2;
    let gap = 10;
    let mut tw = 16 + (tools.len() as i32 + 1) * step + gap + (acts.len() as i32 + 1) * step - 2;
    if !colors.is_empty() {
        tw += (QUICK as i32) * SW + BS + 4 + gap;
    }
    if !sizes.is_empty() {
        tw += 3 * step + gap;
    }
    let th = 44;
    let x = (sel.x + (sel.w - tw) / 2).clamp(6, (w - tw - 6).max(6));
    let mut y = sel.bottom() + 10;
    if y + th > h - 6 {
        y = sel.y - th - 34;
        if y < 6 {
            y = sel.bottom() - th - 10;
        }
    }
    let r = R::new(x, y, tw, th);
    ui.cv.pxbox(r, &BoxStyle::new(t.panel.alpha(0.97), t.border.lerp(t.red, 0.5)).shadow(4));
    ui.zone(r, Act::Btn("none"), Cur::Default);
    let by = r.y + 7;
    let mut bx = r.x + 8;
    let line = |ui: &mut Ui, bx: &mut i32| {
        ui.cv.fill(R::new(*bx + 4, by + 4, 1, BS - 8), t.border);
        *bx += gap;
    };
    ui.button(R::new(bx, by, BS, BS), "", "cursor", Tone::Ghost, sn.tool == Tool::Select, true, Act::Btn("t:select"));
    bx += step;
    for it in tools {
        let on = TOOLS.iter().any(|x| x.2 == it.act && x.0 == sn.tool);
        ui.button(R::new(bx, by, BS, BS), "", it.icon, Tone::Ghost, on, true, Act::Btn(it.act));
        bx += step;
    }
    line(ui, &mut bx);
    let mut more = R::new(bx, by, BS, BS);
    if !colors.is_empty() {
        for (i, c) in sn.quick.iter().enumerate() {
            swatch(ui, R::new(bx + 2, by + 6, 18, 18), *c, sn.slot == i, Act::Quick(i));
            bx += SW;
        }
        // ещё цвета: кнопка — уголок палитры
        more = R::new(bx + 2, by, BS, BS);
        ui.button(more, "", "", Tone::Ghost, sn.pop == Pop::Colors, true, Act::Btn("colors"));
        for (i, c) in [(0, 2), (4, 2), (8, 2), (2, 3), (6, 3), (10, 3), (0, 4), (4, 4), (8, 4)].into_iter().enumerate() {
            let c = hsv(c.0 as f32 / 12.0, SHADES[c.1 - 1].0, SHADES[c.1 - 1].1);
            ui.cv.fill(R::new(more.x + 8 + i as i32 % 3 * 5, more.y + 8 + i as i32 / 3 * 5, 4, 4), c);
        }
        bx += BS + 4;
        line(ui, &mut bx);
    }
    if !sizes.is_empty() {
        // толщина: три точки разного размера
        for (d, act) in [(2, "s:2"), (4, "s:4"), (8, "s:8")] {
            let br = R::new(bx, by, BS, BS);
            let on = sn.size == d;
            ui.button(br, "", "", Tone::Ghost, on, true, Act::Btn(act));
            ui.cv.fill(R::new(br.x + (BS - d) / 2, br.y + (BS - d) / 2, d, d), if on { t.text_hi } else { t.text_dim });
            bx += step;
        }
        line(ui, &mut bx);
    }
    for it in acts {
        if it.key == "record" {
            crate::recbar::toggle(ui, R::new(bx, by, BS, BS), false);
            bx += step;
            continue;
        }
        let tone = if it.key == "save" { Tone::Primary } else { Tone::Ghost };
        let on = !sn.busy && (it.key != "undo" || !sn.marks.is_empty());
        ui.button(R::new(bx, by, BS, BS), "", it.icon, tone, false, on, Act::Btn(it.act));
        bx += step;
    }
    let gear = R::new(bx, by, BS, BS);
    ui.button(gear, "", "gear", Tone::Ghost, sn.pop == Pop::Items, true, Act::Btn("items"));

    match sn.pop {
        Pop::None => tip(ui, sn, r, w),
        Pop::Colors if !colors.is_empty() => colors_pop(ui, sn, place(r, more, (12 * SW + 18, 6 * SW + 62), w, h)),
        Pop::Colors => {}
        Pop::Items => items_pop(ui, sn, place(r, gear, (3 * 152 + 20, (ITEMS.len() as i32 + 2) / 3 * 32 + 44), w, h)),
    }
}

/// место раскрытого над панелью bar у кнопки at: сверху, не влезло — снизу
fn place(bar: R, at: R, (pw, ph): (i32, i32), w: i32, h: i32) -> R {
    let x = (at.x + (at.w - pw) / 2).clamp(6, (w - pw - 6).max(6));
    let below = bar.bottom() + 8;
    let y = if bar.y - ph - 8 >= 6 || below + ph > h - 6 { (bar.y - ph - 8).max(6) } else { below };
    R::new(x, y, pw, ph)
}

fn sheet(ui: &mut Ui, r: R) {
    let t = ui.t;
    ui.cv.pxbox(r, &BoxStyle::new(t.panel.alpha(0.98), t.red).shadow(4));
    ui.zone(r, Act::Btn("none"), Cur::Default);
}

fn colors_pop(ui: &mut Ui, sn: &Snap, r: R) {
    sheet(ui, r);
    let t = ui.t;
    let cur = sn.quick[sn.slot];
    for (i, c) in palette().into_iter().enumerate() {
        let (cx, cy) = ((i % HUES) as i32, (i / HUES) as i32);
        swatch(ui, R::new(r.x + 11 + cx * SW, r.y + 11 + cy * SW, 18, 18), c, c == cur, Act::Color(c.0 & 0xffffff));
    }
    let y = r.bottom() - 38;
    ui.cv.fill(R::new(r.x + 11, y + 4, 20, 20), cur);
    ui.cv.outline(R::new(r.x + 11, y + 4, 20, 20), t.text_dim, 1);
    ui.text_in(PX, R::new(r.x + 38, y, 70, 28), &format!("#{:06x}", cur.0 & 0xffffff), t.text);
    ui.button(R::new(r.x + 108, y, 118, 28), "с экрана", "drop", Tone::Plain, sn.grab, true, Act::Btn("grab"));
    ui.button(R::new(r.right() - 41, y, 30, 28), "", "reload", Tone::Ghost, false, true, Act::Btn("reset"));
}

fn items_pop(ui: &mut Ui, sn: &Snap, r: R) {
    sheet(ui, r);
    let t = ui.t;
    ui.text_in(PX, R::new(r.x + 12, r.y + 6, r.w - 24, 24), "что на панели", t.text_dim);
    for (i, it) in ITEMS.iter().enumerate() {
        let b = R::new(r.x + 10 + i as i32 % 3 * 152, r.y + 34 + i as i32 / 3 * 32, 148, 28);
        let on = !sn.hide.iter().any(|h| h == it.key);
        let icon = if it.icon.is_empty() { "screen" } else { it.icon };
        ui.button(b, it.name, if on { icon } else { "eye_off" }, if on { Tone::Plain } else { Tone::Ghost }, false, true, Act::Item(it.key));
    }
}

/// подсказка к кнопке под курсором
pub fn tip(ui: &mut Ui, sn: &Snap, bar: R, w: i32) {
    let t = ui.t;
    let Some((_, px, py)) = &sn.ptr else { return };
    let tip = ui.zones.iter().rev().find(|z| z.r.contains(*px as f64, *py as f64)).and_then(|z| match &z.act {
        Act::Btn(a) => tip_of(a),
        _ => None,
    });
    if let Some(tip) = tip {
        let tw = ui.w(PX, tip) + 18;
        let r = R::new((*px - tw / 2).clamp(4, (w - tw - 4).max(4)), if bar.y > 40 { bar.y - 28 } else { bar.bottom() + 6 }, tw, 22);
        ui.cv.pxbox(r, &BoxStyle::new(t.panel, t.red));
        ui.text_center(PX, r, tip, t.text);
    }
}

fn tip_of(a: &str) -> Option<&'static str> {
    Some(match a {
        "t:select" => "выделение · 1",
        "t:pen" => "перо · 2",
        "t:rect" => "рамка · 3",
        "t:arrow" => "стрелка · 4",
        "t:marker" => "маркер · 5",
        "t:mosaic" => "мозаика · 6",
        "t:count" => "номерок · 7",
        "t:pick" => "пипетка: цвет в буфер · 8",
        "colors" => "ещё цвета",
        "items" => "что на панели",
        "ocr" => "текст в буфер (tesseract)",
        "qr" => "QR-код в буфер",
        "undo" => "отменить · ctrl+z",
        "copy" => "в буфер · ctrl+c",
        "save" => "сохранить · enter",
        "saveas" => "сохранить как… · ctrl+s",
        "close" => "отмена · esc",
        "s:2" | "s:4" | "s:8" => "толщина · колесо",
        _ => return crate::recbar::tip(a),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_is_wide_and_has_no_twins() {
        let p = palette();
        assert_eq!(p.len(), 72);
        let set: std::collections::HashSet<u32> = p.iter().map(|c| c.0).collect();
        assert_eq!(set.len(), p.len());
        assert_eq!((p[0].0 & 0xffffff, p[HUES - 1].0 & 0xffffff), (0xffffff, 0));
        assert!(p.iter().all(|c| c.0 >> 24 == 255));
    }

    #[test]
    fn own_colours_lie_over_the_usual_ones() {
        let t = yami_px::look::Look::load("shot").theme;
        let q = quick(&["".into(), "#123456".into(), "junk".into()], &t);
        assert_eq!((q[0], q[1], q[2]), (defaults(&t)[0], C::hex(0x123456), defaults(&t)[2]));
        // лишние цвета из файла не ломают панель
        assert_eq!(quick(&vec!["#ffffff".into(); 40], &t).len(), QUICK);
    }

    #[test]
    fn a_hidden_item_leaves_the_panel_and_select_stays() {
        let t = yami_px::look::Look::load("shot").theme;
        let mut sn = Snap::mock(1280, 720, true, &t, None);
        let count = |sn: &Snap| groups(sn).iter().map(|g| g.len()).sum::<usize>();
        assert_eq!(count(&sn), ITEMS.len());
        sn.hide = vec!["pen".into(), "colors".into(), "unknown".into()];
        assert_eq!(count(&sn), ITEMS.len() - 2);
        sn.hide = ITEMS.iter().map(|i| i.key.to_string()).collect();
        assert_eq!(count(&sn), 0);
        // у каждого инструмента с клавишей есть пункт
        assert!(TOOLS.iter().skip(1).all(|x| ITEMS.iter().any(|i| i.act == x.2)));
    }
}

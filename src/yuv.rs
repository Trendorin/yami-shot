// Кадр экрана → то, что ест кодировщик: NV12 (BT.709, 16–235) для видео или BGRA для гифки.
// Свой перевод вместо swscale: одинаковый проход по всем пикселям компилятор раскладывает на AVX2,
// а считаются только строки, которые изменились (повреждение кадра приходит от композитора).

use std::ops::Range;

/// как лежит пиксель в памяти: байт на точку и места R, G, B
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Px {
    Bgrx,
    Rgbx,
    Bgr,
    Rgb,
}

impl Px {
    pub fn bytes(self) -> usize {
        match self {
            Px::Bgrx | Px::Rgbx => 4,
            Px::Bgr | Px::Rgb => 3,
        }
    }
}

/// исходный кадр: строки с шагом stride; flip — снизу вверх (y_invert)
pub struct Src<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub px: Px,
    pub w: usize,
    pub h: usize,
    pub flip: bool,
}

impl<'a> Src<'a> {
    #[inline(always)]
    fn row(&self, y: usize) -> &'a [u8] {
        let y = if self.flip { self.h - 1 - y } else { y };
        &self.data[y * self.stride..y * self.stride + self.w * self.px.bytes()]
    }

    /// данных хватает на весь кадр: дальше строки берутся без сомнений
    fn whole(&self) -> bool {
        self.h > 0 && self.stride >= self.w * self.px.bytes() && self.stride.checked_mul(self.h).is_some_and(|n| self.data.len() >= n)
    }
}

/// байт в кадре NV12 чётного размера w×h
pub fn nv12_len(w: usize, h: usize) -> usize {
    w * h * 3 / 2
}

/// строки в виде кадра: перевёрнутый кадр переворачивает и повреждение; края — чётные (цвет общий на две строки)
fn rows_of(src: &Src, rows: Range<usize>, h: usize) -> Range<usize> {
    let r = if src.flip { src.h.saturating_sub(rows.end)..src.h.saturating_sub(rows.start) } else { rows };
    (r.start.min(h) & !1)..(r.end.min(h).next_multiple_of(2)).min(h)
}

/// строки rows кадра src — в NV12 размера w×h (оба чётные и не больше кадра)
pub fn nv12(src: &Src, rows: Range<usize>, (w, h): (usize, usize), out: &mut [u8]) {
    if !src.whole() || w % 2 != 0 || h % 2 != 0 || w > src.w || h > src.h || out.len() < nv12_len(w, h) {
        return;
    }
    let rows = rows_of(src, rows, h);
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: проверено выше, что процессор умеет avx2
        unsafe { nv12_avx2(src, rows, (w, h), out) };
        return;
    }
    nv12_any(src, rows, (w, h), out);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn nv12_avx2(src: &Src, rows: Range<usize>, size: (usize, usize), out: &mut [u8]) {
    nv12_any(src, rows, size, out)
}

#[inline(always)]
fn nv12_any(src: &Src, rows: Range<usize>, size: (usize, usize), out: &mut [u8]) {
    match src.px {
        Px::Bgrx => pass::<4, 2, 0>(src, rows, size, out),
        Px::Rgbx => pass::<4, 0, 2>(src, rows, size, out),
        Px::Bgr => pass::<3, 2, 0>(src, rows, size, out),
        Px::Rgb => pass::<3, 0, 2>(src, rows, size, out),
    }
}

/// N — байт на точку, R и B — места красного и синего (зелёный всегда второй)
#[inline(always)]
fn pass<const N: usize, const R: usize, const B: usize>(src: &Src, rows: Range<usize>, (w, h): (usize, usize), out: &mut [u8]) {
    let (luma, chroma) = out.split_at_mut(w * h);
    for y in rows.step_by(2) {
        let (a, b) = (&src.row(y)[..w * N], &src.row(y + 1)[..w * N]);
        let (la, lb) = luma[y * w..y * w + 2 * w].split_at_mut(w);
        for (row, l) in [(a, la), (b, lb)] {
            for (p, l) in row.as_chunks::<N>().0.iter().zip(l) {
                // множители в сумме 220/256: белый — 235, чёрный — 16
                *l = (16 + ((47 * p[R] as u32 + 157 * p[1] as u32 + 16 * p[B] as u32 + 128) >> 8)) as u8;
            }
        }
        let uv = &mut chroma[y / 2 * w..y / 2 * w + w];
        let pairs = a.chunks_exact(2 * N).zip(b.chunks_exact(2 * N));
        for ((p, q), uv) in pairs.zip(uv.as_chunks_mut::<2>().0) {
            let s = |i: usize| p[i] as i32 + p[N + i] as i32 + q[i] as i32 + q[N + i] as i32;
            let (r, g, b) = (s(R), s(1), s(B));
            uv[0] = (128 + ((-26 * r - 86 * g + 112 * b + 512) >> 10)) as u8;
            uv[1] = (128 + ((112 * r - 102 * g - 10 * b + 512) >> 10)) as u8;
        }
    }
}

/// строки rows кадра — в BGRA без прозрачности: гифке нужны точные цвета, без прореживания
pub fn bgra(src: &Src, rows: Range<usize>, (w, h): (usize, usize), out: &mut [u8]) {
    if !src.whole() || w > src.w || h > src.h || out.len() < w * h * 4 {
        return;
    }
    for y in rows_of(src, rows, h) {
        let to = out[y * w * 4..(y + 1) * w * 4].as_chunks_mut::<4>().0;
        let from = src.row(y);
        match src.px {
            Px::Bgrx => to.iter_mut().zip(from.as_chunks::<4>().0).for_each(|(q, p)| *q = [p[0], p[1], p[2], 255]),
            Px::Rgbx => to.iter_mut().zip(from.as_chunks::<4>().0).for_each(|(q, p)| *q = [p[2], p[1], p[0], 255]),
            Px::Bgr => to.iter_mut().zip(from.as_chunks::<3>().0).for_each(|(q, p)| *q = [p[0], p[1], p[2], 255]),
            Px::Rgb => to.iter_mut().zip(from.as_chunks::<3>().0).for_each(|(q, p)| *q = [p[2], p[1], p[0], 255]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(px: Px, c: [u8; 3], w: usize, h: usize) -> Vec<u8> {
        let one: Vec<u8> = match px {
            Px::Bgrx => vec![c[2], c[1], c[0], 0],
            Px::Rgbx => vec![c[0], c[1], c[2], 0],
            Px::Bgr => vec![c[2], c[1], c[0]],
            Px::Rgb => c.to_vec(),
        };
        one.repeat(w * h)
    }

    /// эталон по формулам BT.709 с плавающей точкой
    fn exact(c: [u8; 3]) -> [i32; 3] {
        let [r, g, b] = c.map(|v| v as f64 / 255.0);
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        [(16.0 + 219.0 * y).round() as i32, (128.0 + 224.0 * (b - y) / 1.8556).round() as i32, (128.0 + 224.0 * (r - y) / 1.5748).round() as i32]
    }

    #[test]
    fn colours_match_bt709_in_every_layout() {
        for px in [Px::Bgrx, Px::Rgbx, Px::Bgr, Px::Rgb] {
            for c in [[255, 255, 255], [0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255], [229, 72, 77], [58, 159, 208], [128, 128, 128]] {
                let data = solid(px, c, 6, 4);
                let src = Src { data: &data, stride: 6 * px.bytes(), px, w: 6, h: 4, flip: false };
                let mut out = vec![0; nv12_len(6, 4)];
                nv12(&src, 0..4, (6, 4), &mut out);
                let e = exact(c);
                let got = [out[0] as i32, out[24] as i32, out[25] as i32];
                assert!(got.iter().zip(e).all(|(a, b)| (a - b).abs() <= 2), "{px:?} {c:?}: {got:?} vs {e:?}");
                assert!(out[..24].iter().all(|v| *v == out[0]) && out[24..].as_chunks::<2>().0.iter().all(|v| *v == [out[24], out[25]]));
            }
        }
    }

    #[test]
    fn only_the_damaged_rows_are_written_and_a_flipped_frame_flips_them() {
        let data = solid(Px::Bgrx, [255, 255, 255], 4, 8);
        for (flip, want) in [(false, 2..4), (true, 4..6)] {
            let src = Src { data: &data, stride: 16, px: Px::Bgrx, w: 4, h: 8, flip };
            let mut out = vec![0; nv12_len(4, 8)];
            nv12(&src, 3..4, (4, 8), &mut out);
            for y in 0..8 {
                assert_eq!(out[y * 4] != 0, want.contains(&y), "flip {flip}, row {y}");
            }
        }
    }

    #[test]
    fn a_short_or_odd_frame_is_left_alone() {
        let data = solid(Px::Bgrx, [255, 255, 255], 5, 4);
        let src = Src { data: &data, stride: 20, px: Px::Bgrx, w: 5, h: 5, flip: false };
        let mut out = vec![0; nv12_len(4, 4)];
        nv12(&src, 0..4, (4, 4), &mut out);
        assert!(out.iter().all(|v| *v == 0));
        // нечётный край кадра отрезается: 5 → 4
        let src = Src { data: &data, stride: 20, px: Px::Bgrx, w: 5, h: 4, flip: false };
        nv12(&src, 0..4, (4, 4), &mut out);
        assert!(out.iter().all(|v| *v != 0));
        let mut out = vec![0; 4 * 4 * 4];
        bgra(&src, 0..4, (4, 4), &mut out);
        assert!(out.iter().all(|v| *v == 255));
    }

    /// скорость, а не правильность: cargo test --release -- --ignored speed --nocapture
    #[test]
    #[ignore]
    fn speed() {
        let (w, h) = (1920, 1080);
        let data: Vec<u8> = (0..w * h * 4).map(|i| (i * 7) as u8).collect();
        let mut out = vec![0; nv12_len(w, h)];
        for px in [Px::Bgrx, Px::Rgb] {
            let src = Src { data: &data, stride: w * px.bytes(), px, w, h, flip: false };
            let t = std::time::Instant::now();
            for _ in 0..100 {
                nv12(std::hint::black_box(&src), 0..h, (w, h), &mut out);
            }
            println!("{px:?}: {:?} per frame", t.elapsed() / 100);
        }
    }
}

// Матрёшка для трубы в ffmpeg: несжатые кадры и звук с точными отметками времени. Поэтому запись честно
// неровная: экран не меняется — кадров нет, кодировщик спит, а пауза просто не попадает в отметки.

use std::io::{self, Write};

/// что в дорожке с кадрами
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Raw {
    Nv12,
    Bgra,
}

pub struct Spec {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub raw: Raw,
    /// дорожек звука: s16le, стерео, 48 кГц
    pub tracks: usize,
}

pub const RATE: u32 = 48_000;
const VIDEO: u8 = 1;
const AUDIO: u8 = 2;

/// элемент EBML: идентификатор как есть, длина всегда восемью байтами — считать нечего
fn el(id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = open(id, body.len() as u64);
    v.extend_from_slice(body);
    v
}

fn open(id: u32, len: u64) -> Vec<u8> {
    let b = id.to_be_bytes();
    let mut v: Vec<u8> = b[b.iter().position(|x| *x != 0).unwrap_or(3)..].to_vec();
    v.extend_from_slice(&(len | 1 << 56).to_be_bytes());
    v
}

fn num(id: u32, n: u64) -> Vec<u8> {
    el(id, &n.to_be_bytes())
}

fn group(id: u32, parts: &[Vec<u8>]) -> Vec<u8> {
    el(id, &parts.concat())
}

/// заголовок: дальше идут кластеры, конца у сегмента нет (длина «неизвестна»)
pub fn header(s: &Spec) -> Vec<u8> {
    let mut v = group(0x1A45DFA3, &[num(0x4286, 1), num(0x42F7, 1), num(0x42F2, 4), num(0x42F3, 8), el(0x4282, b"matroska"), num(0x4287, 4), num(0x4285, 2)]);
    v.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    // отметки времени — в миллисекундах
    v.extend(group(0x1549A966, &[num(0x2AD7B1, 1_000_000), el(0x4D80, b"yami-shot"), el(0x5741, b"yami-shot")]));
    let four: &[u8; 4] = match s.raw {
        Raw::Nv12 => b"NV12",
        Raw::Bgra => b"BGRA",
    };
    let mut pic = vec![num(0xB0, s.w as u64), num(0xBA, s.h as u64), el(0x2EB524, four)];
    if s.raw == Raw::Nv12 {
        // BT.709, 16–235: ровно так считает yuv.rs
        pic.push(group(0x55B0, &[num(0x55B1, 1), num(0x55B9, 1), num(0x55BA, 1), num(0x55BB, 1)]));
    }
    let track = |n: u8, kind: u64, codec: &[u8]| vec![num(0xD7, n as u64), num(0x73C5, n as u64), num(0x83, kind), num(0x9C, 0), el(0x86, codec)];
    let mut video = track(VIDEO, 1, b"V_UNCOMPRESSED");
    video.push(num(0x23E383, 1_000_000_000 / s.fps.max(1) as u64));
    video.push(group(0xE0, &pic));
    let mut tracks = vec![group(0xAE, &video)];
    for i in 0..s.tracks {
        let mut a = track(AUDIO + i as u8, 2, b"A_PCM/INT/LIT");
        a.push(group(0xE1, &[el(0xB5, &(RATE as f64).to_be_bytes()), num(0x9F, 2), num(0x6264, 16)]));
        tracks.push(group(0xAE, &a));
    }
    v.extend(group(0x1654AE6B, &tracks));
    v
}

/// кластер из одного блока: заголовок пишется отдельно, данные уходят в трубу без копии
fn block(w: &mut impl Write, track: u8, ms: u64, data: &[u8]) -> io::Result<()> {
    let time = num(0xE7, ms);
    // дорожка, отметка от начала кластера (0), флаг «ключевой»
    let lead = [0x80 | track, 0, 0, 0x80];
    let body = (lead.len() + data.len()) as u64;
    let simple = open(0xA3, body);
    let mut head = open(0x1F43B675, time.len() as u64 + simple.len() as u64 + body);
    head.extend(time);
    head.extend(simple);
    head.extend(lead);
    w.write_all(&head)?;
    w.write_all(data)
}

pub fn video(w: &mut impl Write, ms: u64, frame: &[u8]) -> io::Result<()> {
    block(w, VIDEO, ms, frame)
}

pub fn audio(w: &mut impl Write, track: usize, ms: u64, pcm: &[u8]) -> io::Result<()> {
    block(w, AUDIO + track as u8, ms, pcm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_and_ids_are_plain_ebml() {
        assert_eq!(el(0xD7, &[1]), [0xD7, 1, 0, 0, 0, 0, 0, 0, 1, 1]);
        assert_eq!(open(0x1F43B675, 300), [0x1F, 0x43, 0xB6, 0x75, 1, 0, 0, 0, 0, 0, 1, 44]);
        let mut v = vec![];
        video(&mut v, 1500, &[7; 10]).unwrap();
        // длина кластера сходится с тем, что записано
        let len = u64::from_be_bytes(v[4..12].try_into().unwrap()) & !(1 << 56);
        assert_eq!(len as usize, v.len() - 12);
        assert!(v.ends_with(&[0x81, 0, 0, 0x80, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7]));
    }

    /// настоящий ffprobe читает и размер, и отметки (нет ffprobe — проверять нечем)
    #[test]
    fn ffprobe_reads_the_stream() {
        let Some(probe) = yami_px::paths::find_exe("ffprobe") else { return };
        for (raw, fmt, len) in [(Raw::Nv12, "nv12", 16 * 8 * 3 / 2), (Raw::Bgra, "bgra", 16 * 8 * 4)] {
            let mut v = header(&Spec { w: 16, h: 8, fps: 30, raw, tracks: 1 });
            for (ms, d) in [(0, 0u8), (40, 90), (1400, 200)] {
                video(&mut v, ms, &vec![d; len]).unwrap();
                audio(&mut v, 0, ms, &[0; 1920]).unwrap();
            }
            let dir = yami_px::paths::private_tmp("yami-mkv").unwrap();
            let f = dir.join("t.mkv");
            std::fs::write(&f, &v).unwrap();
            let o = std::process::Command::new(&probe).args(["-v", "error", "-show_entries", "stream=codec_name,pix_fmt,width,height,sample_rate:packet=pts_time,stream_index", "-of", "csv=p=0"]).arg(&f).output().unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            let s = String::from_utf8_lossy(&o.stdout).into_owned();
            assert!(o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
            assert!(s.contains(&format!("rawvideo,16,8,{fmt}")) && s.contains("pcm_s16le,48000"), "{s}");
            assert!(s.contains("0,0.040000") && s.contains("0,1.400000") && s.contains("1,1.400000"), "{s}");
        }
    }
}

// Кодировщик записи — ffmpeg отдельным процессом: кадры и звук приходят трубой (mkv.rs), сети и
// чужих файлов он не видит. Видеокарта, если она умеет, иначе процессор; гифка — через снимок без потерь.

use crate::cfg::Cfg;
use crate::mkv::Raw;
use std::ffi::OsString;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fmt {
    Mp4,
    Webm,
    Gif,
}

impl Fmt {
    pub fn from_id(s: &str) -> Fmt {
        match s {
            "webm" => Fmt::Webm,
            "gif" => Fmt::Gif,
            _ => Fmt::Mp4,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Fmt::Mp4 => "mp4",
            Fmt::Webm => "webm",
            Fmt::Gif => "gif",
        }
    }
    pub fn raw(self) -> Raw {
        match self {
            // у гифки цвета точные: сжатие цвета вдвое размыло бы края букв
            Fmt::Gif => Raw::Bgra,
            _ => Raw::Nv12,
        }
    }
}

/// чем кодировать картинку
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Enc {
    Vaapi(String),
    Nvenc,
    X264,
    Openh264,
    Vp9,
    Rgb264,
    Ffv1,
}

impl Enc {
    fn name(&self) -> &'static str {
        match self {
            Enc::Vaapi(_) => "h264_vaapi",
            Enc::Nvenc => "h264_nvenc",
            Enc::X264 => "libx264",
            Enc::Openh264 => "libopenh264",
            Enc::Vp9 => "libvpx-vp9",
            Enc::Rgb264 => "libx264rgb",
            Enc::Ffv1 => "ffv1",
        }
    }
}

/// размер, частота и качество картинки: из них — ключи кодировщика
#[derive(Clone, Copy)]
pub struct Pic {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    /// 0 — меньше файл, 1 — обычно, 2 — лучше картинка
    pub quality: usize,
}

pub fn quality(s: &str) -> usize {
    match s {
        "small" => 0,
        "high" => 2,
        _ => 1,
    }
}

/// нитей кодировщику — по потоку точек, а не по числу ядер: каждая держит свои кадры в памяти
fn x264_threads(p: &Pic) -> u64 {
    (p.w as u64 * p.h as u64 * p.fps as u64 / 30_000_000 + 1).clamp(2, 8)
}

fn enc_args(e: &Enc, p: &Pic, turn: &str) -> Vec<String> {
    let q = |t: [u32; 3]| t[p.quality.min(2)].to_string();
    let mut vf: Vec<&str> = if turn.is_empty() { vec![] } else { vec![turn] };
    let mut v: Vec<String> = vec!["-c:v".into(), e.name().into()];
    let mut add = |a: &[&str]| v.extend(a.iter().map(|s| s.to_string()));
    let gop = (p.fps * 5).to_string();
    match e {
        Enc::Vaapi(_) => {
            vf.extend(["format=nv12", "hwupload"]);
            add(&["-rc_mode", "CQP", "-qp", &q([29, 23, 18]), "-g", &gop]);
        }
        Enc::Nvenc => add(&["-preset", "p4", "-rc", "vbr", "-cq", &q([31, 25, 19]), "-b:v", "0", "-g", &gop, "-pix_fmt", "yuv420p"]),
        Enc::X264 => add(&["-preset", "veryfast", "-crf", &q([28, 22, 17]), "-g", &gop, "-threads", &x264_threads(p).to_string(), "-rc-lookahead", "15", "-pix_fmt", "yuv420p"]),
        Enc::Openh264 => {
            // у него нет постоянного качества: битрейт от числа точек
            let rate = (p.w as u64 * p.h as u64 * p.fps.max(1) as u64) as f64 * [0.05, 0.1, 0.2][p.quality.min(2)];
            add(&["-b:v", &(rate as u64).clamp(400_000, 60_000_000).to_string(), "-g", &gop, "-pix_fmt", "yuv420p"]);
        }
        Enc::Vp9 => add(&["-deadline", "realtime", "-cpu-used", "8", "-row-mt", "1", "-tile-columns", "2", "-crf", &q([40, 32, 24]), "-b:v", "0", "-g", &gop, "-pix_fmt", "yuv420p"]),
        Enc::Rgb264 => add(&["-preset", "ultrafast", "-qp", "0", "-pix_fmt", "bgr24"]),
        Enc::Ffv1 => add(&["-level", "3", "-slices", "4", "-pix_fmt", "bgr0"]),
    }
    if !matches!(e, Enc::Rgb264 | Enc::Ffv1) {
        add(&["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"]);
    }
    if !vf.is_empty() {
        v.extend(["-vf".into(), vf.join(",")]);
    }
    v
}

/// ключ устройства стоит до входа
fn device(e: &Enc) -> Vec<String> {
    match e {
        Enc::Vaapi(d) => vec!["-vaapi_device".into(), d.clone()],
        _ => vec![],
    }
}

/// узлы видеокарт, которые кодируют через VAAPI: у NVIDIA свой путь
fn vaapi_nodes() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir("/dev/dri").into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.starts_with("renderD")).collect();
    v.sort();
    v.retain(|n| std::fs::read_to_string(format!("/sys/class/drm/{n}/device/vendor")).map_or(true, |s| s.trim() != "0x10de"));
    v.into_iter().map(|n| format!("/dev/dri/{n}")).collect()
}

/// что пробовать по порядку. Маленькая область процессору почти ничего не стоит, а выглядит лучше
fn order(fmt: Fmt, want: &str, p: &Pic) -> Vec<Enc> {
    match fmt {
        Fmt::Webm => vec![Enc::Vp9],
        Fmt::Gif => vec![Enc::Rgb264, Enc::Ffv1],
        Fmt::Mp4 => {
            let gpu = || vaapi_nodes().into_iter().map(Enc::Vaapi).chain([Enc::Nvenc]);
            let cpu = [Enc::X264, Enc::Openh264];
            let small = (p.w * p.h) as u64 * p.fps as u64 <= 1280 * 720 * 30;
            // видеокарты не берутся за совсем маленькую картинку
            let tiny = p.w < 256 || p.h < 256;
            match want {
                "cpu" => cpu.into(),
                _ if tiny => cpu.into(),
                "auto" if small => cpu.into_iter().chain(gpu()).collect(),
                _ => gpu().chain(cpu).collect(),
            }
        }
    }
}

fn base(ffmpeg: &Path) -> Command {
    let mut c = Command::new(ffmpeg);
    c.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
    c
}

/// имена кодировщиков, с которыми собран этот ffmpeg
fn built(ffmpeg: &Path) -> Vec<String> {
    let Ok(o) = Command::new(ffmpeg).args(["-hide_banner", "-loglevel", "error", "-encoders"]).stdin(Stdio::null()).output() else { return vec![] };
    String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.split_whitespace().nth(1).map(str::to_string)).collect()
}

/// первый, который и правда закодировал пару кадров этого размера: драйвер бывает без нужного
pub fn choose(ffmpeg: &Path, fmt: Fmt, want: &str, p: &Pic) -> Option<Enc> {
    let have = built(ffmpeg);
    let list: Vec<Enc> = order(fmt, want, p).into_iter().filter(|e| have.iter().any(|h| h == e.name())).collect();
    list.into_iter().find(|e| {
        // программные есть — значит, работают
        if !matches!(e, Enc::Vaapi(_) | Enc::Nvenc) {
            return true;
        }
        let spec = crate::mkv::Spec { w: p.w, h: p.h, fps: p.fps, raw: Raw::Nv12, tracks: 0 };
        let mut c = base(ffmpeg);
        c.args(device(e)).args(["-f", "matroska", "-i", "pipe:0"]).args(enc_args(e, p, "")).args(["-f", "null", "-"]);
        let Ok(mut ch) = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
        if let Some(mut i) = ch.stdin.take() {
            use std::io::Write;
            let frame = vec![128u8; crate::yuv::nv12_len(p.w as usize, p.h as usize)];
            let _ = i.write_all(&crate::mkv::header(&spec));
            for k in 0..2 {
                let _ = crate::mkv::video(&mut i, k * 40, &frame);
            }
        }
        ch.wait().is_ok_and(|s| s.success())
    })
}

/// настройки одной записи
#[derive(Clone)]
pub struct Job {
    pub ffmpeg: PathBuf,
    pub fmt: Fmt,
    pub enc: Enc,
    pub pic: Pic,
    /// дорожек звука: каждая отдельно, сводит ffmpeg
    pub tracks: usize,
    /// повёрнутый монитор: фильтр, который ставит картинку прямо
    pub turn: &'static str,
}

/// процесс с хвостом его жалоб: пригодится, если он упадёт
pub struct Proc {
    pub child: Child,
    err: Arc<Mutex<String>>,
}

impl Proc {
    fn spawn(mut c: Command) -> std::io::Result<Proc> {
        use std::os::unix::process::CommandExt;
        // своя группа: Ctrl+C в терминале останавливает запись, а не портит файл; игре и шеллу — дорогу
        c.process_group(0).stderr(Stdio::piped());
        // SAFETY: между fork и exec зовётся только setpriority — она безопасна в этом месте
        unsafe {
            c.pre_exec(|| {
                libc::setpriority(libc::PRIO_PROCESS, 0, 5);
                Ok(())
            });
        }
        let mut child = c.spawn()?;
        let err = Arc::new(Mutex::new(String::new()));
        if let Some(e) = child.stderr.take() {
            let to = err.clone();
            std::thread::spawn(move || {
                // последняя строка, не длиннее 300 знаков: болтливый ffmpeg память не съест
                let mut r = std::io::BufReader::new(e);
                let mut buf = Vec::new();
                while (&mut r).take(4096).read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                    let s = String::from_utf8_lossy(&buf).trim().chars().take(300).collect::<String>();
                    if let (false, Ok(mut t)) = (s.is_empty(), to.lock()) {
                        *t = s;
                    }
                    buf.clear();
                }
            });
        }
        Ok(Proc { child, err })
    }

    pub fn complaint(&self) -> String {
        std::thread::sleep(std::time::Duration::from_millis(30));
        self.err.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// дождаться; cancel — человек передумал: процесс снимается сразу
    pub fn finish(&mut self, cancel: &dyn Fn() -> bool) -> Result<(), String> {
        loop {
            match self.child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(()),
                Ok(Some(s)) => {
                    let e = self.complaint();
                    return Err(if e.is_empty() { format!("ffmpeg: {s}") } else { e });
                }
                Ok(None) if cancel() => {
                    self.kill();
                    return Err(String::new());
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Proc {
    /// чужих процессов после записи не остаётся
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.kill();
        }
    }
}

fn record_args(j: &Job, out: &Path) -> Vec<OsString> {
    let mut v: Vec<String> = device(&j.enc);
    // размеры и цвета уже в заголовке: угадывать нечего, первый кадр сразу идёт в дело
    v.extend(["-protocol_whitelist", "pipe,file", "-probesize", "32", "-analyzeduration", "0", "-f", "matroska", "-i", "pipe:0"].map(String::from));
    match j.tracks {
        0 => v.extend(["-map", "0:v"].map(String::from)),
        1 => v.extend(["-map", "0:v", "-map", "0:a"].map(String::from)),
        n => {
            let ins: String = (0..n).map(|i| format!("[0:a:{i}]")).collect();
            v.extend(["-filter_complex".into(), format!("{ins}amix=inputs={n}:normalize=0,alimiter=limit=0.97:level=0[a]"), "-map".into(), "0:v".into(), "-map".into(), "[a]".into()]);
        }
    }
    // время кадров — как пришло, с точностью до миллисекунды, а не по сетке частоты
    v.extend(["-fps_mode", "passthrough", "-enc_time_base:v", "1:1000"].map(String::from));
    v.extend(enc_args(&j.enc, &j.pic, j.turn));
    if j.tracks > 0 {
        let a: &[&str] = if j.fmt == Fmt::Webm { &["-c:a", "libopus", "-b:a", "128k"] } else { &["-c:a", "aac", "-b:a", "160k"] };
        v.extend(a.iter().map(|s| s.to_string()));
    }
    v.extend(["-map_metadata", "-1"].map(String::from));
    match j.fmt {
        // оглавление в начале файла: ролик играет, не докачавшись
        Fmt::Mp4 => v.extend(["-movflags", "+faststart", "-video_track_timescale", "1000", "-f", "mp4"].map(String::from)),
        Fmt::Webm => v.extend(["-f", "webm"].map(String::from)),
        Fmt::Gif => v.extend(["-f", "matroska"].map(String::from)),
    }
    let mut v: Vec<OsString> = v.into_iter().map(Into::into).collect();
    v.push("-y".into());
    v.push(file(out));
    v
}

/// путь для ffmpeg: «file:» — имя с двоеточием или дефисом не станет протоколом или ключом
fn file(p: &Path) -> OsString {
    let mut s = OsString::from("file:");
    s.push(p);
    s
}

/// кодировщик с открытой трубой
pub fn start(j: &Job, out: &Path) -> std::io::Result<Proc> {
    let mut c = base(&j.ffmpeg);
    c.args(record_args(j, out)).stdin(Stdio::piped()).stdout(Stdio::null());
    Proc::spawn(c)
}

/// гифка: краски по всей записи, потом кадры этими красками. Двумя проходами — кадры не копятся в памяти
/// `(w, secs)` — ширина и длина записи
pub fn gif(ffmpeg: &Path, from: &Path, out: &Path, cfg: &Cfg, (w, secs): (u32, f64), cancel: &dyn Fn() -> bool, step: &dyn Fn(f32)) -> Result<(), String> {
    let size = match cfg.gif_width {
        n if n > 0 && w > n => format!("scale={n}:-1:flags=lanczos"),
        _ => "null".into(),
    };
    let colors = [96, 192, 256][quality(&cfg.rec_quality)];
    let dither = match cfg.gif_dither.as_str() {
        "soft" => "sierra2_4a",
        "off" => "none",
        // сетка сжимается вдвое лучше рассеянных точек и не мерцает
        _ => "bayer:bayer_scale=3",
    };
    let pal = from.with_extension("png");
    let whole = secs.max(0.1);
    let run = |c: Command, at: f32, part: f32| -> Result<(), String> {
        let mut c = c;
        c.stdin(Stdio::null()).stdout(Stdio::piped());
        let mut p = Proc::spawn(c).map_err(|e| e.to_string())?;
        let pos = Arc::new(Mutex::new(0f64));
        if let Some(o) = p.child.stdout.take() {
            let pos = pos.clone();
            std::thread::spawn(move || {
                for l in std::io::BufReader::new(o).lines().map_while(Result::ok) {
                    if let (Some(us), Ok(mut p)) = (l.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()), pos.lock()) {
                        *p = us / 1e6;
                    }
                }
            });
        }
        p.finish(&|| {
            let k = pos.lock().map(|p| (*p / whole).clamp(0.0, 1.0)).unwrap_or(0.0) as f32;
            step(at + part * k);
            cancel()
        })
    };
    let input = |c: &mut Command| {
        c.args(["-progress", "pipe:1", "-stats_period", "0.1", "-protocol_whitelist", "file", "-f", "matroska", "-i"]).arg(file(from));
    };
    let mut c = base(ffmpeg);
    input(&mut c);
    c.args(["-vf", &format!("{size},palettegen=max_colors={colors}:stats_mode=diff"), "-update", "1", "-frames:v", "1", "-c:v", "png", "-f", "image2", "-y"]).arg(file(&pal));
    let first = run(c, 0.0, 0.4);
    let r = first.and_then(|_| {
        let mut c = base(ffmpeg);
        input(&mut c);
        c.args(["-protocol_whitelist", "file", "-f", "image2", "-c:v", "png", "-i"]).arg(file(&pal));
        c.args(["-lavfi", &format!("[0:v]{size}[x];[x][1:v]paletteuse=dither={dither}:diff_mode=rectangle"), "-fps_mode", "passthrough", "-enc_time_base:v", "1:100", "-loop", "0", "-f", "gif", "-y"]).arg(file(out));
        run(c, 0.4, 0.6)
    });
    let _ = std::fs::remove_file(&pal);
    r
}

/// готовый файл — на своё место: чужой файл с таким именем не затирается, второй становится «…-2»
pub fn place(part: &Path, to: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput));
    let stem = to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = to.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let a = c(part)?;
    for n in 1..1000 {
        let q = if n == 1 { to.to_path_buf() } else { to.with_file_name(format!("{stem}-{n}{ext}")) };
        let b = c(&q)?;
        // SAFETY: обе строки с нулём на конце и живы до конца вызова
        if unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) } == 0 {
            return Ok(q);
        }
        let e = std::io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EEXIST) => continue,
            // файловая система (NFS, FUSE) так не умеет: занять имя самому и переименовать поверх пустого
            Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => match std::fs::OpenOptions::new().write(true).create_new(true).open(&q) {
                Ok(_) => return std::fs::rename(part, &q).map(|_| q),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            },
            _ => return Err(e),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const PIC: Pic = Pic { w: 320, h: 180, fps: 30, quality: 1 };

    fn frame(fmt: Fmt, k: usize) -> Vec<u8> {
        let n = if fmt == Fmt::Gif { 320 * 180 * 4 } else { 320 * 180 * 3 / 2 };
        (0..n).map(|i| if i / 320 % 40 < k { 200 } else { 60 }).collect()
    }

    /// запись целиком: кадры с неровным временем и звук → файл, который понимает ffprobe
    fn record(fmt: Fmt, tracks: usize) -> Option<String> {
        let (ffmpeg, probe) = (yami_px::paths::find_exe("ffmpeg")?, yami_px::paths::find_exe("ffprobe")?);
        let enc = choose(&ffmpeg, fmt, "cpu", &PIC)?;
        let dir = yami_px::paths::private_tmp("yami-enc").unwrap();
        // имя с дефисом и двоеточием — обычное имя
        let part = dir.join("-a:b.part");
        let j = Job { ffmpeg: ffmpeg.clone(), fmt, enc, pic: PIC, tracks, turn: "" };
        let mut p = start(&j, &part).unwrap();
        let mut i = p.child.stdin.take().unwrap();
        i.write_all(&crate::mkv::header(&crate::mkv::Spec { w: 320, h: 180, fps: 30, raw: fmt.raw(), tracks })).unwrap();
        for (k, ms) in [0, 40, 90, 1500, 2000].into_iter().enumerate() {
            crate::mkv::video(&mut i, ms, &frame(fmt, k * 5)).unwrap();
        }
        for t in 0..tracks {
            for ms in (0..2000).step_by(100) {
                crate::mkv::audio(&mut i, t, ms, &vec![0; 19200]).unwrap();
            }
        }
        drop(i);
        p.finish(&|| false).unwrap();
        let mut done = part.clone();
        if fmt == Fmt::Gif {
            done = dir.join("out.gif");
            gif(&ffmpeg, &part, &done, &Cfg { gif_width: 160, ..Default::default() }, (320, 2.0), &|| false, &|_| {}).unwrap();
        }
        let to = place(&done, &dir.join(format!("x.{}", fmt.id()))).unwrap();
        std::fs::write(&done, b"second").unwrap();
        assert!(place(&done, &to).unwrap().ends_with(format!("x-2.{}", fmt.id())));
        let o = Command::new(probe).args(["-v", "error", "-show_entries", "stream=codec_name,width:format=duration:packet=pts_time,stream_index", "-of", "csv=p=0"]).arg(&to).output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
        Some(String::from_utf8_lossy(&o.stdout).into_owned())
    }

    #[test]
    fn uneven_frames_keep_their_time_in_every_format() {
        for (fmt, tracks, codecs) in [(Fmt::Mp4, 2, &["320", "aac"][..]), (Fmt::Webm, 1, &["vp9", "opus"]), (Fmt::Gif, 0, &["gif,160"])] {
            let Some(s) = record(fmt, tracks) else { continue };
            assert!(codecs.iter().all(|c| s.contains(c)), "{fmt:?}: {s}");
            assert!(s.contains("0,1.5"), "{fmt:?}: the pause between the frames is lost: {s}");
        }
    }

    #[test]
    fn a_small_area_starts_with_the_processor_and_a_full_screen_with_the_card() {
        let big = Pic { w: 2560, h: 1440, fps: 60, quality: 1 };
        assert_eq!(order(Fmt::Mp4, "auto", &PIC)[0], Enc::X264);
        assert!(matches!(order(Fmt::Mp4, "auto", &big)[0], Enc::Vaapi(_) | Enc::Nvenc));
        assert_eq!(order(Fmt::Mp4, "cpu", &big), [Enc::X264, Enc::Openh264]);
        // меньше 256 точек видеокарте не отдать даже по просьбе
        assert_eq!(order(Fmt::Mp4, "gpu", &PIC)[0], Enc::X264);
    }

    #[test]
    fn a_failed_encoder_says_why_and_a_cancelled_one_stops() {
        let Some(sh) = yami_px::paths::find_exe("sh") else { return };
        let mut c = Command::new(&sh);
        c.args(["-c", "echo first >&2; echo no space left >&2; exit 1"]);
        assert_eq!(Proc::spawn(c).unwrap().finish(&|| false), Err("no space left".into()));
        let mut c = Command::new(&sh);
        c.args(["-c", "sleep 20"]);
        let t = std::time::Instant::now();
        assert_eq!(Proc::spawn(c).unwrap().finish(&|| true), Err(String::new()));
        assert!(t.elapsed().as_secs() < 5);
    }
}

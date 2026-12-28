// Настройки yami-shot: ~/.config/yami/shot.json (вид — отдельно, style.json и style.shot.json).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use yami_px::paths;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Cfg {
    /// папка снимков; пусто — «Изображения/Screenshots»
    pub dir: String,
    pub copy: bool,
    pub save: bool,
    pub loupe: bool,
    pub notify: bool,
    /// секунды таймера (кнопка ◷)
    pub delay: u32,
    /// space — готово по пробелу или enter; instant — как только отпустил мышь
    pub confirm: String,
    /// начало имени файла
    pub prefix: String,
    /// чего нет на панели (panel::ITEMS)
    pub hide: Vec<String>,
    /// свои быстрые цвета, #rrggbb по местам; пустая строка — цвет темы
    pub colors: Vec<String>,
    /// запись: mp4, webm или gif
    pub rec_format: String,
    /// кадров в секунду не больше (видео и гифка — порознь)
    pub rec_fps: u32,
    pub gif_fps: u32,
    /// small, normal, high
    pub rec_quality: String,
    /// off, system, mic, both
    pub rec_sound: String,
    pub rec_cursor: bool,
    /// отсчёт перед записью, секунды; 0 — сразу
    pub rec_count: u32,
    /// выделил — сразу запись, без панели
    pub rec_now: bool,
    /// рамка вокруг записываемого
    pub rec_frame: bool,
    /// auto, gpu, cpu
    pub rec_encoder: String,
    /// остановиться самой через столько минут; 0 — без предела
    pub rec_limit: u32,
    /// ширина гифки не больше; 0 — как на экране
    pub gif_width: u32,
    /// полутона гифки: pixel (сетка), soft (рассеянные), off
    pub gif_dither: String,
    /// папка записей; пусто — «Видео/Recordings»
    pub rec_dir: String,
}

impl Default for Cfg {
    fn default() -> Cfg {
        Cfg { dir: String::new(), copy: true, save: true, loupe: true, notify: true, delay: 3, confirm: "space".into(), prefix: "yami".into(), hide: vec![], colors: vec![], rec_format: "mp4".into(), rec_fps: 30, gif_fps: 15, rec_quality: "normal".into(), rec_sound: "off".into(), rec_cursor: true, rec_count: 3, rec_now: false, rec_frame: true, rec_encoder: "auto".into(), rec_limit: 0, gif_width: 800, gif_dither: "pixel".into(), rec_dir: String::new() }
    }
}

fn path() -> PathBuf {
    paths::config_dir().join("yami/shot.json")
}

impl Cfg {
    pub fn load() -> Cfg {
        std::fs::read_to_string(path()).ok().map(|t| paths::lenient_json(&t)).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = paths::write_atomic(&path(), &(serde_json::to_string_pretty(self).unwrap_or_default() + "\n"));
    }

    pub fn folder(&self) -> PathBuf {
        let d = self.dir.trim();
        if d.is_empty() {
            paths::pictures().join("Screenshots")
        } else {
            paths::expand(d)
        }
    }

    pub fn rec_folder(&self) -> PathBuf {
        let d = self.rec_dir.trim();
        if d.is_empty() {
            paths::xdg_dir("VIDEOS").unwrap_or_else(|| paths::home().join("Videos")).join("Recordings")
        } else {
            paths::expand(d)
        }
    }

    pub fn instant(&self) -> bool {
        self.confirm == "instant"
    }
}

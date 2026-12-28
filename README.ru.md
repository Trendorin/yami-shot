# yami-shot

[English](README.md) · Русский

Скриншоты для Wayland: экран замирает, ты выделяешь, размечаешь, копируешь или сохраняешь, читаешь
с него текст или QR-код. Работает в любом композиторе с layer-shell и screencopy (niri, Hyprland,
Sway, river, KDE). Часть рабочего стола [yami](https://github.com/Trendorin/yami), которая работает
и сама по себе: шелл yami не нужен.

| нейтральный вид (`plain`) | пиксельный вид (`yami`) |
|---|---|
| ![yami-shot в нейтральном виде](.github/assets/plain.png) | ![yami-shot в пиксельном виде](.github/assets/pixel.png) |

## Что умеет

- Область, окно (в niri, Hyprland и Sway) или весь экран, на всех мониторах сразу, с HiDPI и дробным масштабом
  (при 1.25 вырезается ровно то, что выделено).
- Разметка: перо, рамка, стрелка, маркер, мозаика, чтобы спрятать лишнее, номерки; три толщины;
  отмена и повтор.
- Восемь быстрых цветов на панели и палитра ещё из 72 за ними; любой цвет можно взять прямо с экрана.
  Выбранный остаётся на панели.
- Панель своя: кнопка ⚙ показывает и прячет её пункты.
- Пипетка с лупой: цвет под курсором как `#rrggbb` в буфер обмена.
- Текст из выделения (tesseract; английский, русский, украинский, португальский, испанский,
  немецкий, французский и польский, хоть несколько на одной картинке) и QR-коды (zbar) в буфер
  обмена. Недостающий язык скачивается один раз из tessdata_fast, со сверкой sha256 и без sudo.
- Запись: то же выделение в mp4, webm или гифку (кнопка записи на панели или `yami-shot record`). Маленькая панель со временем,
  паузой и стопом, отсчёт, звук системы и микрофон. Сжимает видеокарта, если умеет (VA-API, NVENC), неподвижный экран
  не стоит ничего, готовый файл сразу в буфере. Нужен ffmpeg.
- Скопировать, сохранить в папку или «сохранить как» через диалог yami-files (или zenity);
  уведомление с миниатюрой и кнопками «открыть» и «папка».

## Установка

**Один файл** (x86_64, glibc 2.34 или новее), а также `grim` и `wl-clipboard` из твоего дистрибутива:

```sh
curl -LO https://github.com/Trendorin/yami/releases/latest/download/yami-shot
chmod +x yami-shot
./yami-shot install
```

Без Rust и root. `install` спросит язык и вид, покажет, что изменит, и запишет в `~/.local` только
после твоего «да» (`--yes` берёт ответы по умолчанию).

**Из исходников** (Rust 1.89 или новее): `git clone https://github.com/Trendorin/yami-shot`, затем
`cargo build --release --locked` и `target/release/yami-shot install`. Библиотека рисования yami-px
приходит при сборке из репозитория [yami](https://github.com/Trendorin/yami).

`yami-shot deps` — что берётся из системы: grim и wl-clipboard; по желанию ffmpeg (запись), tesseract (текст), zbar (QR), yami-files или zenity («сохранить как»). `yami-shot uninstall` убирает
всё обратно.

## Как пользоваться

Повесь на клавишу в своём композиторе, например в niri:

```kdl
binds {
    Print { spawn "yami-shot"; }
    Shift+Print { spawn "yami-shot" "record"; }
}
```

или в Hyprland (`hyprland.lua`):

```lua
hl.bind("Print", hl.dsp.exec_cmd("yami-shot"))
hl.bind("SHIFT + Print", hl.dsp.exec_cmd("yami-shot record"))
```

```sh
yami-shot [area|window|screen] [--delay СЕКУНДЫ]   # второй запуск закрывает открытый оверлей
yami-shot record [area|window|screen] [--mp4|--webm|--gif]   # второй запуск останавливает, файл готов
yami-shot record stop|pause|cancel
yami-shot ocr ФАЙЛ [--lang eng+rus]                # текст с картинки в stdout
yami-shot ocr --setup                              # скачать недостающие языки (без sudo)
yami-shot shot -o ПАПКА                            # оверлей в PNG без Wayland
```

| Клавиши | |
|---|---|
| Space или Enter, Esc | готово (скопировать и сохранить, как настроено ниже), отмена |
| Tab, W, F | область, окно, экран по кругу; окно; экран под курсором |
| 1 … 8 | выделение, перо, рамка, стрелка, маркер, мозаика, номерок, пипетка |
| стрелки, Shift+стрелки | сдвинуть выделение на 1 или 10 пикселей |
| Ctrl+C | скопировать выделение; без выделения — цвет под курсором |
| Ctrl+S | сохранить как… |
| Ctrl+Z, Ctrl+Shift+Z или Ctrl+Y | отменить, повторить |

## Настройки

`~/.config/yami/shot.json`:

| Ключ | По умолчанию | Что |
|---|---|---|
| `dir` | пусто | куда сохранять; пусто — `Изображения/Screenshots` |
| `copy`, `save` | `true`, `true` | что делает «готово»: в буфер обмена, в папку |
| `confirm` | `space` | `space`: готово по Space или Enter; `instant`: как только отпустил мышь |
| `loupe` | `true` | лупа рядом с курсором |
| `notify` | `true` | уведомление с картинкой |
| `delay` | `3` | секунды кнопки-таймера ◷ |
| `prefix` | `yami` | начало имени файла |
| `hide` | `[]` | чего нет на панели: `pen` `rect` `arrow` `marker` `mosaic` `count` `pick` `colors` `sizes` `undo` `ocr` `qr` `copy` `save` `saveas` `close` |
| `colors` | `[]` | свои быстрые цвета по местам, `#rrggbb`; пустая строка оставляет обычный |
| `recFormat` | `mp4` | запись: `mp4`, `webm`, `gif` |
| `recFps`, `gifFps` | `30`, `15` | кадров в секунду у видео и у гифки |
| `recQuality` | `normal` | `small`, `normal`, `high` |
| `recSound` | `off` | `off`, `system`, `mic`, `both` |
| `recCursor`, `recFrame` | `true` | курсор в записи; рамка вокруг области, пока она пишется |
| `recCount`, `recNow` | `3`, `false` | отсчёт в секундах; начинать сразу после выделения |
| `recEncoder` | `auto` | `auto`, `gpu`, `cpu` |
| `recLimit` | `0` | остановить через столько минут; `0` — никогда |
| `gifWidth`, `gifDither` | `800`, `pixel` | наибольшая ширина гифки (`0` — как на экране); полутона `pixel`, `soft`, `off` |
| `recDir` | пусто | папка записей; пусто — `Видео/Recordings` |

## Вид и темы

Без настроек программа выглядит нейтрально: системный шрифт, скруглённые углы, мягкие тени,
светлая или тёмная тема как в системе. Любую часть меняют два файла:

| Файл | Что |
|---|---|
| `~/.config/yami/style.json` | вид всех программ yami: тема пишется один раз, все её берут |
| `~/.config/yami/style.shot.json` | чем yami-shot отличается (только эти ключи) |

| Ключ | Значения |
|---|---|
| `preset` | `plain` (нейтральный) или `yami` (пиксель-арт: целые пиксели, углы с вырезом, шрифт Tiny5 внутри бинаря) |
| `palette`, `accent` | `blood`, `ash`, `sakura`, `amber`, `venom`, `ice`, `dusk`; или любой `#rrggbb`: остальная палитра строится от него |
| `light` | `true` или `false`; нет ключа — как в системе |
| `corners`, `radius` | `notch`, `round` или `square`; радиус в пикселях |
| `shadow`, `bevel` | `hard`, `soft` или `none`; выпуклый край у кнопок |
| `font` | семейство шрифта |
| `animations`, `animSpeed` | вкл/выкл; их длительность (0.5 быстро, 2 медленно) |
| `colors` | любой из `bg panel surface surfaceHi codeBg border dim accent deep glow bright selection text textDim textFaint onAccent textHi ok warn` |
| `lang` | `ru`, `en`, `pt-BR`, `es`, `de`, `fr`, `uk`, `pl`; пусто — как в системе |

Оверлей читает их при каждом запуске. В рабочем столе yami `style.json` пишет сам шелл, а для
`shot.json` есть вкладка настроек «скриншоты».

## Лицензия

MIT

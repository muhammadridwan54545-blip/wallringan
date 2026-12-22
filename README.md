# WallRingan

Wallpaper animasi ringan untuk Windows dan Linux, ditulis dengan Rust.
Pengganti ringan Wallpaper Engine untuk file video/GIF/gambar sendiri,
termasuk yang diambil dari folder Workshop Wallpaper Engine.

## Windows

### Fitur

- Video loop (mp4, webm, mov, mkv, avi, wmv) diputar Media Foundation
  dengan decode hardware, CPU hampir tidak kepakai, tanpa suara.
- GIF animasi dan gambar diam (jpg, png, bmp, webp), tampil cover
  tanpa distorsi.
- Slideshow: pilih folder berisi gambar, berganti tiap 60 detik.
- Otomatis pause saat ada aplikasi fullscreen (game, video).
- Ikon system tray: Pilih Wallpaper, Pause/Lanjutkan, autostart
  saat Windows nyala, Keluar.
- Wallpaper terakhir diingat di `%APPDATA%\WallRingan\wallpaper.txt`.

### Cara pakai

1. Jalankan `wallringan.exe`, ikon muncul di system tray.
2. Klik kanan ikon, pilih **Pilih Wallpaper...**, pilih file video/GIF/gambar.
3. Untuk slideshow folder, tulis path foldernya di
   `%APPDATA%\WallRingan\wallpaper.txt` lalu jalankan ulang.

Catatan: tutup Wallpaper Engine dulu sebelum memakai WallRingan,
keduanya berebut lapisan desktop yang sama.

## Linux (Mint/XFCE)

Di Linux, WallRingan memakai `xwinwrap` untuk membuat jendela di
lapisan desktop dan `mpv` untuk memutarnya. Binary yang sama, tanpa
ikon tray: semua lewat perintah di terminal (atau autostart).

### Syarat

- Sesi **X11** (XFCE di Linux Mint termasuk). Sesi Wayland belum
  didukung.
- Paket `mpv` dan `xwinwrap`:

```sh
sudo apt install mpv xwinwrap
```

### Cara pakai

```sh
wallringan ~/Video/wallpaper.mp4   # pasang video (loop, tanpa suara)
wallringan ~/Gambar/foto.jpg       # gambar diam / GIF juga bisa
wallringan ~/Gambar/slideshow/     # folder gambar: ganti tiap 60 detik
wallringan --pilih                 # pilih file lewat jendela pemilih
wallringan                         # pasang lagi wallpaper terakhir
wallringan --pause                 # tahan wallpaper
wallringan --lanjut                # lanjutkan lagi
wallringan --stop                  # hentikan wallpaper
wallringan --autostart             # nyala otomatis saat login
wallringan --autostart-off         # matikan nyala otomatis
wallringan --help                  # bantuan
```

- Video/GIF/gambar tampil cover-crop memenuhi layar, tanpa suara,
  decode hardware dipakai bila aman (`--hwdec=auto-safe` di mpv).
- Memasang wallpaper baru otomatis mengganti yang sedang jalan.
- Wallpaper terakhir diingat di
  `~/.config/wallringan/wallpaper.txt` (menghormati `XDG_CONFIG_HOME`),
  jadi `wallringan` tanpa argumen — termasuk dari autostart
  (`~/.config/autostart/wallringan.desktop`) — memasangnya lagi.

### Keterbatasan Linux (v1)

- Hanya X11; Wayland belum didukung.
- Belum ada ikon system tray; kendali lewat perintah di atas.
- Belum ada pause otomatis saat aplikasi fullscreen (di Windows ada);
  pakai `wallringan --pause` / `--lanjut` manual.
- Satu wallpaper untuk semua monitor (fullscreen mengikuti layar
  utama xwinwrap).

## Build

```sh
cargo build --release
```

Hasil: `target/release/wallringan` di Linux,
`target\release\wallringan.exe` di Windows. Satu file, tanpa installer.
Di Linux, `mpv` dan `xwinwrap` tetap perlu terpasang di sistem
(lihat Syarat di atas).

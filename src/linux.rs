//! WallRingan untuk Linux (Mint/XFCE, X11).
//!
//! Cara kerja: `xwinwrap` membuat jendela di lapisan desktop (di belakang
//! ikon), lalu `mpv` memutar video/GIF/gambar di jendela itu. WallRingan
//! sendiri hanya pengatur: memilih file, mengingat wallpaper terakhir,
//! dan menghentikan/menahan proses pemutarnya.
//!
//! Syarat: sesi X11 (bukan Wayland) dan paket `mpv` + `xwinwrap`
//! terpasang (`sudo apt install mpv xwinwrap`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};
use std::time::Duration;

use std::os::unix::process::CommandExt;

const EKSTENSI_VIDEO: &[&str] = &["mp4", "webm", "mov", "mkv", "avi", "wmv"];
const EKSTENSI_GAMBAR: &[&str] = &["jpg", "jpeg", "png", "bmp", "webp"];

pub fn jalan() {
    let arg: Vec<String> = env::args().skip(1).collect();
    let kode = match arg.first().map(|s| s.as_str()) {
        None => pulihkan(),
        Some("--help") | Some("-h") | Some("bantuan") => {
            tampilkan_bantuan();
            0
        }
        Some("--pilih") => pilih_file(),
        Some("--stop") => hentikan(true),
        Some("--pause") => sinyal_ke_pemutar("-STOP", "Wallpaper ditahan (pause)."),
        Some("--lanjut") => sinyal_ke_pemutar("-CONT", "Wallpaper dilanjutkan."),
        Some("--autostart") => atur_autostart(true),
        Some("--autostart-off") => atur_autostart(false),
        Some(opsi) if opsi.starts_with('-') => {
            eprintln!("Opsi tidak dikenal: {opsi}\n");
            tampilkan_bantuan();
            2
        }
        Some(path) => pasang(Path::new(path)),
    };
    exit(kode);
}

fn tampilkan_bantuan() {
    println!(
        "\
WallRingan — wallpaper animasi ringan untuk Windows dan Linux (Mint/XFCE).

Cara pakai (Linux):
  wallringan [path]        Pasang file video/GIF/gambar, atau folder
                           berisi gambar untuk slideshow (60 detik/gambar).
                           Tanpa path: pasang lagi wallpaper terakhir.
  wallringan --pilih       Pilih file lewat jendela pemilih file.
  wallringan --pause       Tahan wallpaper yang sedang jalan.
  wallringan --lanjut      Lanjutkan wallpaper yang ditahan.
  wallringan --stop        Hentikan wallpaper.
  wallringan --autostart   Nyalakan otomatis saat login.
  wallringan --autostart-off
                           Matikan nyala otomatis saat login.
  wallringan --help        Tampilkan bantuan ini.

Syarat Linux: sesi X11 dan paket mpv + xwinwrap
(sudo apt install mpv xwinwrap)."
    );
}

// ---------------------------------------------------------------- lokasi

fn dir_config() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("wallringan");
        }
    }
    let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config").join("wallringan")
}

fn file_terakhir() -> PathBuf {
    dir_config().join("wallpaper.txt")
}

fn file_pid() -> PathBuf {
    dir_config().join("wallringan.pid")
}

fn file_autostart() -> PathBuf {
    // ~/.config/autostart/wallringan.desktop (hormati XDG_CONFIG_HOME).
    dir_config()
        .parent()
        .map(|p| p.join("autostart").join("wallringan.desktop"))
        .unwrap_or_else(|| PathBuf::from("wallringan.desktop"))
}

// ---------------------------------------------------------------- perintah

fn pulihkan() -> i32 {
    let tersimpan = fs::read_to_string(file_terakhir())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match tersimpan {
        Some(path) => pasang(Path::new(&path)),
        None => {
            println!(
                "Belum ada wallpaper tersimpan.\n\
                 Pasang dulu, contoh: wallringan ~/Video/wallpaper.mp4\n\
                 atau pilih lewat jendela: wallringan --pilih"
            );
            0
        }
    }
}

fn pilih_file() -> i32 {
    let mut ekstensi: Vec<&str> = Vec::new();
    ekstensi.extend_from_slice(EKSTENSI_VIDEO);
    ekstensi.push("gif");
    ekstensi.extend_from_slice(EKSTENSI_GAMBAR);
    let dipilih = rfd::FileDialog::new()
        .set_title("Pilih Wallpaper — WallRingan")
        .add_filter("Video, GIF, dan gambar", &ekstensi)
        .pick_file();
    match dipilih {
        Some(path) => pasang(&path),
        None => {
            println!("Pemilihan dibatalkan.");
            0
        }
    }
}

/// Pasang wallpaper dari file atau folder. Mengembalikan kode keluar.
fn pasang(path: &Path) -> i32 {
    let path = match path.canonicalize() {
        Ok(p) => p,
        Err(_) => {
            eprintln!("File/folder tidak ditemukan: {}", path.display());
            return 1;
        }
    };

    // Kumpulkan file yang akan diputar mpv.
    let (berkas, slideshow) = if path.is_dir() {
        let mut isi: Vec<PathBuf> = match fs::read_dir(&path) {
            Ok(entri) => entri
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file() && ekstensi_didukung(p, true))
                .collect(),
            Err(e) => {
                eprintln!("Folder tidak bisa dibaca: {} ({e})", path.display());
                return 1;
            }
        };
        isi.sort();
        if isi.is_empty() {
            eprintln!(
                "Folder {} tidak berisi gambar/GIF yang didukung \
                 (jpg, png, bmp, webp, gif).",
                path.display()
            );
            return 1;
        }
        (isi, true)
    } else if ekstensi_didukung(&path, false) {
        (vec![path.clone()], false)
    } else {
        eprintln!(
            "Format tidak didukung: {}\n\
             Yang didukung: video ({}), GIF, dan gambar ({}).",
            path.display(),
            EKSTENSI_VIDEO.join(", "),
            EKSTENSI_GAMBAR.join(", ")
        );
        return 1;
    };

    if let Err(pesan) = cek_syarat() {
        eprintln!("{pesan}");
        return 1;
    }

    // Argumen mpv: tanpa suara, cover-crop (panscan), decode hardware
    // bila aman, tanpa antarmuka pemutar.
    let mut arg_mpv: Vec<String> = [
        "-wid",
        "WID",
        "--no-audio",
        "--no-osc",
        "--no-osd-bar",
        "--no-input-default-bindings",
        "--cursor-autohide=no",
        "--panscan=1.0",
        "--hwdec=auto-safe",
        "--really-quiet",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if slideshow {
        arg_mpv.push("--loop-playlist=inf".to_string());
        arg_mpv.push("--image-display-duration=60".to_string());
    } else {
        arg_mpv.push("--loop-file=inf".to_string());
        if ekstensi(&berkas[0]).is_some_and(|e| EKSTENSI_GAMBAR.contains(&e.as_str())) {
            // Gambar diam: tampil terus, jangan keluar sendiri.
            arg_mpv.push("--image-display-duration=inf".to_string());
        }
    }
    for b in &berkas {
        arg_mpv.push(b.to_string_lossy().into_owned());
    }

    // Wallpaper lama diganti hanya setelah yang baru lolos pemeriksaan.
    hentikan(false);

    // xwinwrap: jendela fullscreen di lapisan desktop, tanpa input/fokus,
    // di bawah jendela lain. WID diganti xwinwrap dengan id jendelanya.
    let mut perintah = Command::new("xwinwrap");
    perintah
        .args(["-fs", "-fdt", "-ni", "-nf", "-b", "-ov", "--", "mpv"])
        .args(&arg_mpv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0); // grup sendiri: gampang dihentikan/ditahan
    let mut anak = match perintah.spawn() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Gagal menjalankan xwinwrap: {e}");
            return 1;
        }
    };
    let pid = anak.id();

    // Beri waktu sebentar; kalau langsung mati, laporkan apa adanya
    // (biasanya DISPLAY tidak ada / sesi bukan X11).
    std::thread::sleep(Duration::from_millis(400));
    match anak.try_wait() {
        Ok(Some(status)) => {
            eprintln!(
                "Wallpaper gagal jalan (xwinwrap keluar: {status}).\n\
                 Pastikan kamu memakai sesi X11 (di Mint: pilihan sesi \
                 \"Xfce\"/\"Cinnamon (X11)\" di layar login), bukan Wayland."
            );
            return 1;
        }
        Ok(None) => {}
        Err(_) => {}
    }
    // Anak dibiarkan jalan sebagai daemon; jangan ditunggu.
    std::mem::forget(anak);

    if let Err(e) = simpan_keadaan(&path, pid) {
        eprintln!("Wallpaper jalan, tapi keadaan gagal disimpan: {e}");
    }
    if slideshow {
        println!(
            "Slideshow jalan: {} gambar dari {}, berganti tiap 60 detik.",
            berkas.len(),
            path.display()
        );
    } else {
        println!("Wallpaper terpasang: {}", path.display());
    }
    0
}

fn hentikan(beritahu: bool) -> i32 {
    let Some(pid) = baca_pid() else {
        if beritahu {
            println!("Tidak ada wallpaper WallRingan yang sedang jalan.");
        }
        return 0;
    };
    if !proses_hidup(pid) {
        let _ = fs::remove_file(file_pid());
        if beritahu {
            println!("Tidak ada wallpaper WallRingan yang sedang jalan.");
        }
        return 0;
    }
    kirim_sinyal(pid, "-TERM");
    // Tunggu sebentar sampai benar-benar mati, lalu paksa bila perlu.
    for _ in 0..20 {
        if !proses_hidup(pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if proses_hidup(pid) {
        kirim_sinyal(pid, "-KILL");
    }
    let _ = fs::remove_file(file_pid());
    if beritahu {
        println!("Wallpaper dihentikan.");
    }
    0
}

fn sinyal_ke_pemutar(sinyal: &str, pesan: &str) -> i32 {
    let Some(pid) = baca_pid().filter(|p| proses_hidup(*p)) else {
        eprintln!("Tidak ada wallpaper WallRingan yang sedang jalan.");
        return 1;
    };
    if kirim_sinyal(pid, sinyal) {
        println!("{pesan}");
        0
    } else {
        eprintln!("Gagal mengirim sinyal ke proses wallpaper (pid {pid}).");
        1
    }
}

fn atur_autostart(nyala: bool) -> i32 {
    let berkas = file_autostart();
    if !nyala {
        return match fs::remove_file(&berkas) {
            Ok(()) => {
                println!("Autostart dimatikan ({} dihapus).", berkas.display());
                0
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                println!("Autostart memang belum terpasang.");
                0
            }
            Err(e) => {
                eprintln!("Gagal menghapus {}: {e}", berkas.display());
                1
            }
        };
    }
    let exe = env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "wallringan".to_string());
    let isi = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=WallRingan\n\
         Comment=Wallpaper animasi ringan\n\
         Exec=\"{exe}\"\n\
         Icon=video-x-generic\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n"
    );
    let hasil = berkas
        .parent()
        .map(fs::create_dir_all)
        .transpose()
        .and_then(|_| fs::write(&berkas, isi));
    match hasil {
        Ok(()) => {
            println!(
                "Autostart dinyalakan: {}.\n\
                 Wallpaper terakhir akan dipasang lagi tiap login.",
                berkas.display()
            );
            0
        }
        Err(e) => {
            eprintln!("Gagal menulis {}: {e}", berkas.display());
            1
        }
    }
}

// ---------------------------------------------------------------- pembantu

fn ekstensi(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

/// `hanya_gambar` untuk isi folder slideshow (video tidak ikut slideshow).
fn ekstensi_didukung(path: &Path, hanya_gambar: bool) -> bool {
    match ekstensi(path) {
        Some(e) => {
            EKSTENSI_GAMBAR.contains(&e.as_str())
                || e == "gif"
                || (!hanya_gambar && EKSTENSI_VIDEO.contains(&e.as_str()))
        }
        None => false,
    }
}

fn ada_di_path(program: &str) -> bool {
    env::var_os("PATH")
        .map(|paths| {
            env::split_paths(&paths).any(|dir| {
                let calon = dir.join(program);
                calon.is_file()
            })
        })
        .unwrap_or(false)
}

fn cek_syarat() -> Result<(), String> {
    let mut kurang: Vec<&str> = Vec::new();
    if !ada_di_path("mpv") {
        kurang.push("mpv");
    }
    if !ada_di_path("xwinwrap") {
        kurang.push("xwinwrap");
    }
    if !kurang.is_empty() {
        return Err(format!(
            "Paket {} belum terpasang. Pasang dulu:\n  sudo apt install mpv xwinwrap",
            kurang.join(" dan ")
        ));
    }
    if env::var_os("DISPLAY").is_none_or(|d| d.is_empty()) {
        return Err(
            "DISPLAY tidak ditemukan. WallRingan Linux butuh sesi X11 \
             (bukan Wayland dan bukan terminal tanpa desktop)."
                .to_string(),
        );
    }
    Ok(())
}

fn simpan_keadaan(path: &Path, pid: u32) -> std::io::Result<()> {
    fs::create_dir_all(dir_config())?;
    fs::write(file_terakhir(), format!("{}\n", path.display()))?;
    fs::write(file_pid(), format!("{pid}\n"))?;
    Ok(())
}

fn baca_pid() -> Option<u32> {
    fs::read_to_string(file_pid())
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|p| *p > 1)
}

fn proses_hidup(pid: u32) -> bool {
    // /proc lebih pasti daripada menebak dari sinyal.
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Kirim sinyal ke seluruh grup proses pemutar (xwinwrap + mpv).
fn kirim_sinyal(pid: u32, sinyal: &str) -> bool {
    Command::new("kill")
        .args([sinyal, "--", &format!("-{pid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

//! WallRingan — wallpaper animasi ringan untuk Windows dan Linux.
//!
//! Windows: jendela kita ditempel ke WorkerW, lapisan di belakang ikon
//! desktop. Video diputar Media Foundation (decode hardware, CPU hampir
//! tidak kepakai), GIF dan gambar digambar pakai GDI. Otomatis pause
//! saat ada aplikasi fullscreen.
//!
//! Linux (Mint/XFCE, X11): lihat `src/linux.rs` — xwinwrap + mpv.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
fn main() {
    linux::jalan();
}

#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    eprintln!("WallRingan hanya berjalan di Windows dan Linux.");
}

#[cfg(windows)]
fn main() {
    windows_app::jalan();
}

#[cfg(windows)]
mod windows_app {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use windows::core::{implement, w, BSTR, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_SDK_VERSION,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateCompatibleDC, DeleteDC, DeleteObject, EndPaint, GetDC, ReleaseDC,
        SelectObject, SetStretchBltMode, StretchBlt, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS, HALFTONE, HBITMAP, PAINTSTRUCT, SRCCOPY,
    };
    use windows::Win32::Media::MediaFoundation::{
        IMFMediaEngine, IMFMediaEngineClassFactory, IMFMediaEngineNotify,
        IMFMediaEngineNotify_Impl, MFCreateAttributes, MFCreateDXGIDeviceManager,
        MFStartup, CLSID_MFMediaEngineClassFactory, MFSTARTUP_FULL, MF_MEDIA_ENGINE_CALLBACK,
        MF_MEDIA_ENGINE_DXGI_MANAGER,
        MF_MEDIA_ENGINE_PLAYBACK_HWND, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
    };
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    const WM_TRAY: u32 = WM_APP + 1;
    const MENU_PILIH: usize = 1;
    const MENU_PAUSE: usize = 2;
    const MENU_AUTOSTART: usize = 3;
    const MENU_KELUAR: usize = 4;
    const MENU_FOLDER: usize = 5;
    const TIMER_ID: usize = 1;

    enum Mode {
        Kosong,
        Video,
        Gambar { bingkai: Vec<Bingkai>, indeks: usize, berikut: Instant },
        Slideshow { daftar: Vec<PathBuf>, indeks: usize, berikut: Instant, gambar: Option<Bingkai> },
    }

    struct Bingkai {
        lebar: i32,
        tinggi: i32,
        bgra: Vec<u8>,
        durasi: Duration,
    }

    struct Keadaan {
        jendela_wallpaper: HWND,
        jendela_tray: HWND,
        mesin: Option<IMFMediaEngine>,
        mode: Mode,
        pause_manual: bool,
        pause_fullscreen: bool,
        berkas: Option<PathBuf>,
    }

    thread_local! {
        static KEADAAN: RefCell<Option<Keadaan>> = const { RefCell::new(None) };
    }
    static BERHENTI: AtomicBool = AtomicBool::new(false);

    fn lebar_layar() -> i32 {
        unsafe { GetSystemMetrics(SM_CXSCREEN) }
    }
    fn tinggi_layar() -> i32 {
        unsafe { GetSystemMetrics(SM_CYSCREEN) }
    }

    /// Cari WorkerW: lapisan di belakang ikon desktop.
    fn cari_workerw() -> Option<HWND> {
        unsafe {
            let progman = FindWindowW(w!("Progman"), PCWSTR::null()).ok()?;
            // Pesan ajaib: minta Explorer membuat WorkerW.
            let mut hasil: usize = 0;
            SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL,
                1000,
                Some(&mut hasil),
            );

            extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
                unsafe {
                    let shell = FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), PCWSTR::null());
                    if shell.is_ok() {
                        if let Ok(worker) =
                            FindWindowExW(None, Some(hwnd), w!("WorkerW"), PCWSTR::null())
                        {
                            *(lparam.0 as *mut HWND) = worker;
                        }
                    }
                }
                windows::core::BOOL(1)
            }

            let mut workerw = HWND::default();
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut workerw as *mut HWND as isize));
            if workerw.0.is_null() {
                None
            } else {
                Some(workerw)
            }
        }
    }

    fn folder_config() -> PathBuf {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(appdata).join("WallRingan")
    }

    fn catat_log(pesan: &str) {
        let folder = folder_config();
        let _ = std::fs::create_dir_all(&folder);
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join("log.txt"))
        {
            let _ = writeln!(f, "{}", pesan);
        }
    }

    fn simpan_config(berkas: &Path) {
        let folder = folder_config();
        let _ = std::fs::create_dir_all(&folder);
        let _ = std::fs::write(folder.join("wallpaper.txt"), berkas.to_string_lossy().as_bytes());
    }

    fn baca_config() -> Option<PathBuf> {
        let isi = std::fs::read_to_string(folder_config().join("wallpaper.txt")).ok()?;
        let p = PathBuf::from(isi.trim());
        if p.exists() {
            Some(p)
        } else {
            None
        }
    }

    fn ekstensi(berkas: &Path) -> String {
        berkas
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }

    /// Penerima event mesin video. Atribut callback ini wajib ada,
    /// tanpa ini CreateInstance gagal dan video tidak pernah tampil.
    #[implement(IMFMediaEngineNotify)]
    struct PenerimaEvent;

    impl IMFMediaEngineNotify_Impl for PenerimaEvent_Impl {
        fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> windows::core::Result<()> {
            // Event 18 = timeupdate, datang tiap frame, jangan dicatat.
            if event != 18 {
                catat_log(&format!("event mesin video: {} {} {}", event, param1, param2));
            }
            Ok(())
        }
    }

    fn buat_mesin_video(jendela: HWND) -> Option<IMFMediaEngine> {
        unsafe {
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                catat_log(&format!("MFStartup gagal: {:?}", e));
                return None;
            }
            // Mode windowed: cukup PLAYBACK_HWND. Kalau DXGI manager ikut
            // dipasang, engine masuk mode windowless dan menunggu
            // TransferVideoFrame dari aplikasi, video tidak pernah tampil.
            // Decode tetap hardware lewat Media Foundation.
            let mut attrs = None;
            if let Err(e) = MFCreateAttributes(&mut attrs, 2) {
                catat_log(&format!("MFCreateAttributes gagal: {:?}", e));
                return None;
            }
            let attrs = attrs?;
            let penerima: IMFMediaEngineNotify = PenerimaEvent.into();
            if let Err(e) = attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &penerima) {
                catat_log(&format!("SetUnknown callback gagal: {:?}", e));
                return None;
            }
            if let Err(e) = attrs.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, jendela.0 as u64) {
                catat_log(&format!("SetUINT64 HWND gagal: {:?}", e));
                return None;
            }

            let factory: IMFMediaEngineClassFactory =
                match CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)
                {
                    Ok(f) => f,
                    Err(e) => {
                        catat_log(&format!("CoCreateInstance factory gagal: {:?}", e));
                        return None;
                    }
                };
            match factory.CreateInstance(0, &attrs) {
                Ok(mesin) => Some(mesin),
                Err(e) => {
                    catat_log(&format!("CreateInstance mesin gagal: {:?}", e));
                    None
                }
            }
        }
    }

    fn muat_gambar(berkas: &Path) -> Option<Vec<Bingkai>> {
        if ekstensi(berkas) == "gif" {
            let data = std::fs::read(berkas).ok()?;
            let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(data)).ok()?;
            use image::AnimationDecoder;
            let mut hasil = Vec::new();
            for frame in decoder.into_frames() {
                let frame = frame.ok()?;
                let (num, den) = frame.delay().numer_denom_ms();
                let ms = if den == 0 { 100 } else { num / den.max(1) };
                let img = frame.into_buffer();
                hasil.push(bingkai_dari_rgba(img, Duration::from_millis(ms.max(20) as u64)));
                if hasil.len() >= 600 {
                    break; // GIF raksasa: batasi memori
                }
            }
            if hasil.is_empty() {
                None
            } else {
                Some(hasil)
            }
        } else {
            let img = image::open(berkas).ok()?.to_rgba8();
            Some(vec![bingkai_dari_rgba(img, Duration::from_secs(3600))])
        }
    }

    fn bingkai_dari_rgba(img: image::RgbaImage, durasi: Duration) -> Bingkai {
        let (lebar, tinggi) = (img.width() as i32, img.height() as i32);
        let mut bgra = img.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2); // RGBA -> BGRA
        }
        Bingkai { lebar, tinggi, bgra, durasi }
    }

    fn gambar_bingkai(jendela: HWND, b: &Bingkai) {
        unsafe {
            let hdc = GetDC(Some(jendela));
            if hdc.0.is_null() {
                return;
            }
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: b.lebar,
                biHeight: -b.tinggi, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            // Isi layar dengan crop tengah (cover), tanpa distorsi.
            let (lw, lh) = (lebar_layar() as f32, tinggi_layar() as f32);
            let skala = (lw / b.lebar as f32).max(lh / b.tinggi as f32);
            let (dw, dh) = ((b.lebar as f32 * skala) as i32, (b.tinggi as f32 * skala) as i32);
            let (dx, dy) = ((lebar_layar() - dw) / 2, (tinggi_layar() - dh) / 2);
            SetStretchBltMode(hdc, HALFTONE);
            StretchDIBits(
                hdc,
                dx,
                dy,
                dw,
                dh,
                0,
                0,
                b.lebar,
                b.tinggi,
                Some(b.bgra.as_ptr() as *const std::ffi::c_void),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            ReleaseDC(Some(jendela), hdc);
        }
    }

    /// Hancurkan jendela anak sisa mesin video. Mesin video membuat
    /// jendela anak sendiri di dalam jendela wallpaper; kalau tidak
    /// dibersihkan, frame video terakhir membeku menutupi wallpaper
    /// gambar berikutnya.
    fn bersihkan_jendela_anak(induk: HWND) {
        unsafe {
            extern "system" fn cb(hwnd: HWND, _lparam: LPARAM) -> windows::core::BOOL {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                windows::core::BOOL(1)
            }
            let _ = EnumChildWindows(Some(induk), Some(cb), LPARAM(0));
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(induk), None, true);
            let _ = windows::Win32::Graphics::Gdi::UpdateWindow(induk);
        }
    }

    fn terapkan_wallpaper(k: &mut Keadaan, berkas: PathBuf) {
        // Matikan mesin video lama.
        if let Some(mesin) = k.mesin.take() {
            unsafe {
                let _ = mesin.Pause();
                let _ = mesin.Shutdown();
            }
        }
        bersihkan_jendela_anak(k.jendela_wallpaper);
        let ext = ekstensi(&berkas);
        if berkas.is_dir() {
            let mut daftar: Vec<PathBuf> = std::fs::read_dir(&berkas)
                .map(|isi| {
                    isi.filter_map(|e| e.ok().map(|e| e.path()))
                        .filter(|p| {
                            matches!(
                                ekstensi(p).as_str(),
                                "jpg" | "jpeg" | "png" | "bmp" | "webp"
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            daftar.sort();
            if daftar.is_empty() {
                k.mode = Mode::Kosong;
                return;
            }
            let gambar = muat_gambar(&daftar[0]).and_then(|mut v| v.drain(..).next());
            if let Some(g) = &gambar {
                gambar_bingkai(k.jendela_wallpaper, g);
            }
            k.mode = Mode::Slideshow {
                daftar,
                indeks: 0,
                berikut: Instant::now() + Duration::from_secs(60),
                gambar,
            };
        } else if matches!(ext.as_str(), "mp4" | "webm" | "mov" | "mkv" | "avi" | "wmv" | "m4v") {
            match buat_mesin_video(k.jendela_wallpaper) {
                Some(mesin) => unsafe {
                    let _ = mesin.SetMuted(true);
                    let _ = mesin.SetLoop(true);
                    let sumber = BSTR::from(berkas.to_string_lossy().as_ref());
                    let hasil_sumber = mesin.SetSource(&sumber);
                    let hasil_play = if k.pause_manual || k.pause_fullscreen {
                        Ok(())
                    } else {
                        mesin.Play()
                    };
                    catat_log(&format!(
                        "video {} SetSource={:?} Play={:?}",
                        berkas.display(),
                        hasil_sumber,
                        hasil_play
                    ));
                    k.mesin = Some(mesin);
                    k.mode = Mode::Video;
                },
                None => {
                    catat_log(&format!("video {} mesin gagal dibuat", berkas.display()));
                    k.mode = Mode::Kosong;
                }
            }
        } else if let Some(bingkai) = muat_gambar(&berkas) {
            gambar_bingkai(k.jendela_wallpaper, &bingkai[0]);
            let durasi = bingkai[0].durasi;
            k.mode = Mode::Gambar {
                bingkai,
                indeks: 0,
                berikut: Instant::now() + durasi,
            };
        } else {
            k.mode = Mode::Kosong;
            return;
        }
        k.berkas = Some(berkas.clone());
        simpan_config(&berkas);
    }

    fn ada_fullscreen() -> bool {
        unsafe {
            let depan = GetForegroundWindow();
            if depan.0.is_null() {
                return false;
            }
            let mut kelas = [0u16; 64];
            let n = GetClassNameW(depan, &mut kelas);
            let nama = String::from_utf16_lossy(&kelas[..n.max(0) as usize]);
            if matches!(nama.as_str(), "Progman" | "WorkerW" | "SHELLDLL_DefView") {
                return false;
            }
            let mut r = RECT::default();
            if GetWindowRect(depan, &mut r).is_err() {
                return false;
            }
            r.left <= 0
                && r.top <= 0
                && r.right >= lebar_layar()
                && r.bottom >= tinggi_layar()
        }
    }

    fn atur_pause(k: &mut Keadaan) {
        let pause = k.pause_manual || k.pause_fullscreen;
        if let Some(mesin) = &k.mesin {
            unsafe {
                if pause {
                    let _ = mesin.Pause();
                } else {
                    let _ = mesin.Play();
                }
            }
        }
    }

    fn autostart_aktif() -> bool {
        unsafe {
            let mut kunci = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
                Some(0),
                KEY_READ,
                &mut kunci,
            )
            .is_err()
            {
                return false;
            }
            let ada = RegQueryValueExW(kunci, w!("WallRingan"), None, None, None, None).is_ok();
            let _ = RegCloseKey(kunci);
            ada
        }
    }

    fn atur_autostart(aktifkan: bool) {
        unsafe {
            let mut kunci = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
                Some(0),
                KEY_WRITE,
                &mut kunci,
            )
            .is_err()
            {
                return;
            }
            if aktifkan {
                if let Ok(exe) = std::env::current_exe() {
                    let nilai: Vec<u16> = format!("\"{}\"", exe.display())
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();
                    let bytes = std::slice::from_raw_parts(
                        nilai.as_ptr() as *const u8,
                        nilai.len() * 2,
                    );
                    let _ = RegSetValueExW(kunci, w!("WallRingan"), Some(0), REG_SZ, Some(bytes));
                }
            } else {
                let _ = RegDeleteValueW(kunci, w!("WallRingan"));
            }
            let _ = RegCloseKey(kunci);
        }
    }

    fn tampilkan_menu(jendela_tray: HWND, pause_manual: bool) {
        unsafe {
            let menu = CreatePopupMenu().unwrap_or_default();
            let _ = AppendMenuW(menu, MF_STRING, MENU_PILIH, w!("Pilih Wallpaper..."));
            let _ = AppendMenuW(menu, MF_STRING, MENU_FOLDER, w!("Pilih Folder Slideshow..."));
            let label_pause = if pause_manual {
                w!("Lanjutkan")
            } else {
                w!("Pause")
            };
            let _ = AppendMenuW(menu, MF_STRING, MENU_PAUSE, label_pause);
            let tanda = if autostart_aktif() {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            let _ = AppendMenuW(menu, tanda, MENU_AUTOSTART, w!("Jalan saat Windows nyala"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_KELUAR, w!("Keluar"));
            let mut titik = windows::Win32::Foundation::POINT::default();
            let _ = GetCursorPos(&mut titik);
            let _ = SetForegroundWindow(jendela_tray);
            let _ = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON,
                titik.x,
                titik.y,
                Some(0),
                jendela_tray,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }

    extern "system" fn proc_tray(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_TRAY => {
                    let klik = (lparam.0 & 0xFFFF) as u32;
                    if klik == WM_RBUTTONUP || klik == WM_LBUTTONUP {
                        // Ambil nilai yang perlu lalu lepas borrow SEBELUM menu
                        // modal dibuka: TrackPopupMenu memompa pesan, timer
                        // 100 ms akan masuk dan borrow_mut saat borrow masih
                        // dipegang = panic, aplikasi mati, ikon tray hilang.
                        let info = KEADAAN.with(|sel| {
                            sel.borrow()
                                .as_ref()
                                .map(|k| (k.jendela_tray, k.pause_manual))
                        });
                        if let Some((jendela_tray, pause_manual)) = info {
                            tampilkan_menu(jendela_tray, pause_manual);
                        }
                    }
                    LRESULT(0)
                }
                WM_COMMAND => {
                    let id = (wparam.0 & 0xFFFF) as usize;
                    match id {
                        MENU_PILIH => {
                            if let Some(berkas) = rfd::FileDialog::new()
                                .set_title("Pilih wallpaper (video, GIF, atau gambar)")
                                .add_filter(
                                    "Wallpaper",
                                    &[
                                        "mp4", "webm", "mov", "mkv", "avi", "wmv", "m4v", "gif",
                                        "jpg", "jpeg", "png", "bmp", "webp",
                                    ],
                                )
                                .pick_file()
                            {
                                KEADAAN.with(|sel| {
                                    if let Some(k) = sel.borrow_mut().as_mut() {
                                        terapkan_wallpaper(k, berkas);
                                    }
                                });
                            }
                        }
                        MENU_FOLDER => {
                            if let Some(folder) = rfd::FileDialog::new()
                                .set_title("Pilih folder gambar untuk slideshow")
                                .pick_folder()
                            {
                                KEADAAN.with(|sel| {
                                    if let Some(k) = sel.borrow_mut().as_mut() {
                                        terapkan_wallpaper(k, folder);
                                    }
                                });
                            }
                        }
                        MENU_PAUSE => {
                            KEADAAN.with(|sel| {
                                if let Some(k) = sel.borrow_mut().as_mut() {
                                    k.pause_manual = !k.pause_manual;
                                    atur_pause(k);
                                }
                            });
                        }
                        MENU_AUTOSTART => atur_autostart(!autostart_aktif()),
                        MENU_KELUAR => {
                            BERHENTI.store(true, Ordering::SeqCst);
                            PostQuitMessage(0);
                        }
                        _ => {}
                    }
                    LRESULT(0)
                }
                WM_TIMER => {
                    KEADAAN.with(|sel| {
                        // try_borrow_mut: kalau handler lain sedang memegang
                        // borrow (menu/dialog modal), lewati tick ini saja.
                        if let Ok(mut pinjam) = sel.try_borrow_mut() {
                            if let Some(k) = pinjam.as_mut() {
                            let fs = ada_fullscreen();
                            if fs != k.pause_fullscreen {
                                k.pause_fullscreen = fs;
                                atur_pause(k);
                            }
                            let sekarang = Instant::now();
                            match &mut k.mode {
                                Mode::Gambar { bingkai, indeks, berikut } => {
                                    if bingkai.len() > 1
                                        && sekarang >= *berikut
                                        && !k.pause_manual
                                        && !k.pause_fullscreen
                                    {
                                        *indeks = (*indeks + 1) % bingkai.len();
                                        gambar_bingkai(k.jendela_wallpaper, &bingkai[*indeks]);
                                        *berikut = sekarang + bingkai[*indeks].durasi;
                                    }
                                }
                                Mode::Slideshow { daftar, indeks, berikut, gambar } => {
                                    if sekarang >= *berikut && !k.pause_manual && !k.pause_fullscreen {
                                        *indeks = (*indeks + 1) % daftar.len();
                                        *gambar = muat_gambar(&daftar[*indeks])
                                            .and_then(|mut v| v.drain(..).next());
                                        if let Some(g) = gambar {
                                            gambar_bingkai(k.jendela_wallpaper, g);
                                        }
                                        *berikut = sekarang + Duration::from_secs(60);
                                    }
                                }
                                _ => {}
                            }
                            }
                        }
                    });
                    LRESULT(0)
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }

    extern "system" fn proc_wallpaper(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            if msg == WM_PAINT {
                let mut ps = PAINTSTRUCT::default();
                let _hdc = BeginPaint(hwnd, &mut ps);
                // Gambar ulang bingkai gambar/GIF setelah Explorer refresh.
                KEADAAN.with(|sel| {
                    if let Ok(pinjam) = sel.try_borrow() {
                        if let Some(k) = pinjam.as_ref() {
                        match &k.mode {
                            Mode::Gambar { bingkai, indeks, .. } => {
                                gambar_bingkai(hwnd, &bingkai[*indeks])
                            }
                            Mode::Slideshow { gambar: Some(g), .. } => gambar_bingkai(hwnd, g),
                            _ => {}
                        }
                        }
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }

    pub fn jalan() {
        unsafe {
            // Satu instance saja: klik shortcut dua kali tidak membuat
            // dua ikon tray yang rebutan lapisan desktop.
            let _mutex = windows::Win32::System::Threading::CreateMutexW(
                None,
                false,
                w!("WallRinganSatuInstance"),
            );
            if windows::Win32::Foundation::GetLastError()
                == windows::Win32::Foundation::ERROR_ALREADY_EXISTS
            {
                return;
            }
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let instance: HINSTANCE = GetModuleHandleW(None)
                .map(|h| HINSTANCE(h.0))
                .unwrap_or_default();

            // Kelas jendela wallpaper.
            let kelas_wp = WNDCLASSW {
                lpfnWndProc: Some(proc_wallpaper),
                hInstance: instance,
                lpszClassName: w!("WallRinganWallpaper"),
                ..Default::default()
            };
            RegisterClassW(&kelas_wp);
            let kelas_tray = WNDCLASSW {
                lpfnWndProc: Some(proc_tray),
                hInstance: instance,
                lpszClassName: w!("WallRinganTray"),
                ..Default::default()
            };
            RegisterClassW(&kelas_tray);

            let workerw = match cari_workerw() {
                Some(w) => w,
                None => return, // Explorer belum siap
            };

            let jendela_wallpaper = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("WallRinganWallpaper"),
                w!("WallRingan"),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                lebar_layar(),
                tinggi_layar(),
                Some(workerw),
                None,
                Some(instance),
                None,
            )
            .unwrap_or_default();
            if jendela_wallpaper.0.is_null() {
                return;
            }

            let jendela_tray = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("WallRinganTray"),
                w!("WallRingan"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
            .unwrap_or_default();

            // Ikon tray.
            let ikon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: jendela_tray,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_TRAY,
                hIcon: ikon,
                ..Default::default()
            };
            let tip: Vec<u16> = "WallRingan — klik kanan untuk menu"
                .encode_utf16()
                .collect();
            nid.szTip[..tip.len().min(127)].copy_from_slice(&tip[..tip.len().min(127)]);
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);

            KEADAAN.with(|sel| {
                *sel.borrow_mut() = Some(Keadaan {
                    jendela_wallpaper,
                    jendela_tray,
                    mesin: None,
                    mode: Mode::Kosong,
                    pause_manual: false,
                    pause_fullscreen: false,
                    berkas: None,
                });
            });

            if let Some(berkas) = baca_config() {
                KEADAAN.with(|sel| {
                    if let Some(k) = sel.borrow_mut().as_mut() {
                        terapkan_wallpaper(k, berkas);
                    }
                });
            }

            SetTimer(Some(jendela_tray), TIMER_ID, 100, None);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if BERHENTI.load(Ordering::SeqCst) {
                    break;
                }
            }

            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            KEADAAN.with(|sel| {
                if let Some(mut k) = sel.borrow_mut().take() {
                    if let Some(mesin) = k.mesin.take() {
                        let _ = mesin.Shutdown();
                    }
                }
            });
            let _ = DestroyWindow(jendela_wallpaper);
            // Minta Explorer menggambar ulang desktop.
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(workerw), None, true);
        }
    }

    // Supaya compiler tidak protes soal import yang hanya dipakai sebagian.
    #[allow(dead_code)]
    fn _pakai(_: HBITMAP) {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ::default());
            let _ = SelectObject(dc, windows::Win32::Graphics::Gdi::HGDIOBJ::default());
            let _ = StretchBlt(dc, 0, 0, 0, 0, Some(dc), 0, 0, 0, 0, SRCCOPY);
        }
    }
}

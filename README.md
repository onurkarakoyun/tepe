# Tepe

<img src="assets/tepe.png" width="72" align="right" alt="Tepe logosu">

Windows için ekranın tepesinde duran küçük bir kişisel asistan: **Nova**. Rust ve saf Win32 ile yazıldı; tek bir exe, kurulum programı yok, az bellek kullanır (boşta birkaç MB).

## Kurulum (başka bir bilgisayara)

1. GitHub'da **Releases** sayfasından en son `tepe.exe`'yi indir.
2. Çift tıkla. Tepe kendini `%LOCALAPPDATA%\Programs\Tepe\` klasörüne kopyalar, Masaüstü ve Başlat menüsüne **Tepe** kısayolu ekler ve oradan açılır.
3. Güncellemek için yeni `tepe.exe`'yi indirip yine çift tıkla: eski sürümü kapatır, yerine geçer. Ayarlar, Gemini anahtarı, takvim bağlantıları ve notlar korunur.

Windows SmartScreen "tanınmayan uygulama" derse **Ek bilgi › Yine de çalıştır**. Ayarlar `HKCU\Software\Tepe`'de, notlar `%APPDATA%\Tepe\notlar.txt`'de durur. Kaldırmak için: Ayarlar › Genel › Çıkış, ardından o klasörü ve kısayolları sil.

## Neler var

- **Ada:** ekranın üst kenarına yapışık çentik, içinde Nova'nın iki gözü. Müzikte sallanır, Claude çalışırken bakınır, arada göz kırpar, etrafa bakar, kalp olur. Üzerine gelince açılır; küçükken tıklamalar arkasına geçer.
  - Başlıkta tarih, hava durumu, **bilgisayarın sesi** (sürüklenebilir) ve saat.
  - **Genel**, **Müzik** (kapak, kontroller, şarkının kendi sesi, sürüklenebilir zaman çizelgesi, zamanlı sözler), **Claude**, **Nova** (Gemini sohbeti), **Sayaç**, **Takvim** (aylık görünüm, birden çok Google/iCloud takvimi, Türkiye tatilleri), **Pano** (yazı ve resim geçmişi, tek tek silme), **Notlar**, **Araçlar**, **Futbol**, **Bildirimler** (goller, kartlar, ilk 11'ler, Claude, sayaç ve yapılacaklar birikir; tıklayınca maç açılır), **Sistem**, **Cihazlar**, **Hava** (hissedilen, nem, rüzgâr, UV, gün doğumu/batımı; 24 saatlik ve 7 günlük tahmin), **Yapılacak** (tarihli ya da tarihsiz yapılacaklar listesi; sona "yarın 14:30", "cuma", "15.12" yazılır, zamanı gelince bildirim gelir).
- **Araçlar:** uyanık tut `Ctrl+Alt+C`, ekran görüntüsü `Ctrl+Alt+S`, renk seçici `Ctrl+Alt+P`, hesap makinesi `Ctrl+Alt+K`, kronometre, ses kaydı `Ctrl+Alt+R` (Belgeler › Tepe Ses Kayıtları), adayı sabitle `Ctrl+Alt+N`. İkinci sayfada: ekran kaydı (Game Bar), ping, çeviri ve AI işlemleri (özetle, düzelt, resmîleştir, kısalt, açıkla; sonuç panoya), uygulama bazlı ses karıştırıcı, Steam ve Epic oyun kütüphanesi, günlük AI kullanımı, AI sohbet.
- **Futbol:** seçilen liglerin ve favori takımların canlı skorları, armalarıyla SofaScore tarzı kartlarda (ESPN, anahtar gerekmez; canlı maç varken 20 sn'de bir yenilenir). Liste SofaScore gibi lige göre gruplu. Maça tıklayınca Özet (goller, kartlar, istatistikler) ve Kadrolar (iki ilk 11 dizilişiyle sahada); takım adına tıklayınca tüm turnuvalardaki (lig, Avrupa, kupa, hazırlık) son maçlar ve fikstür, onlar da tıklanır. Favori takımın ilk 11'i açıklanınca bildirim gelir. Ayarlar › Futbol › Gol efektini dene. Gol olunca ada küçükken bile açılır: zıplayan top, sonra AEK 0-1 GS (atan taraf kalın). Kırmızı kart ve kaçan penaltı da bildirilir.
- **Nova (Gemini):** kendi ücretsiz API anahtarınla. `Ctrl+Alt+G` yazarak, `Ctrl+Alt+Space` sesle sorar; istenirse "Nova" diye seslenince dinler.
- **Görev çubuğu şeridi:** çalan şarkı ve pil seviyeleri, yuvarlak bir çerçeve içinde.
- **Kablosuz cihaz pilleri:** Razer, SteelSeries, HyperX alıcıları ve bağlı tüm Bluetooth cihazları.
- **Claude Code durumu:** hook'lar üzerinden. Oturum yokken Claude sekmesi kullanımı gösterir: 5 saatlik pencerede harcanan token ve sıfırlanmaya kalan süre, son 7 günün günlük dağılımı (~/.claude/projects kayıtlarından hesaplanır; planın kesin limiti bilinmez).
- **Oyun modu:** tam ekran oyun ya da video açıkken gizlenir ve durur.
- **Düzen:** Ayarlar › Düzen'de sekmeler tek tek gizlenir, Genel'deki kartlar (müzik, Claude, Nova, takvim, hava, futbol, sistem, piller, sayaç, bildirimler, yapılacaklar) ▲/▼ ile sıralanır ve kapalı/yarım/tam seçilir; Ayarlar › Araçlar'da araçlar sıralanır, açılıp kapanır ve döşeme boyutu seçilir. Genel sekmesi üstte büyük saati gösterir. Ayarlar açıkken ada ilgili sekmede açık durur, değişiklik anında görünür.
- **Windows ile başlat:** Görev Zamanlayıcı'da oturum açılınca hemen çalışan bir görev (\Tepe) olarak kurulur; diğer başlangıç programlarını beklemez. Görev kurulamazsa eski Run kaydına döner.
- **Özelleştirme:** hangi ekranda, vurgu rengi, ada boyutu, göz animasyonları, pano resim belleği.

## Geliştirme

Gerekenler: [Rust](https://rustup.rs) (stable, `x86_64-pc-windows-msvc`) ve Visual Studio Build Tools'tan **C++ ile masaüstü geliştirme** (MSVC bağlayıcısı ve Windows SDK; `rc.exe` logoyu exe'ye gömer).

```powershell
git clone https://github.com/onurkarakoyun/tepe
cd tepe
cargo build --release
.\target\release\tepe.exe
```

`target` içinden çalışan derlemeler kendini kurmaz; kurulu sürüme dokunmadan denenebilir (aynı anda yalnız bir Tepe çalışır, önce kurulu olanı kapat). Proje yolu çok uzunsa bağlayıcı hata verebilir; `CARGO_TARGET_DIR` ile kısa bir klasör seç. Hesap makinesi testleri: `cargo test`.

Yeni sürüm yayınlamak: `Cargo.toml`'daki sürümü artır, `git tag v0.x.y`, `git push --tags`. GitHub Actions exe'yi derleyip Releases'a ekler.

### Kod haritası

| Dosya | Ne yapar |
|---|---|
| `main.rs` | Giriş; `tepe.exe hook` Claude Code hook'u olarak çalışır |
| `overlay.rs` | Ada ve şerit pencereleri, sekmeler, çizim, fare, kısayollar |
| `canvas.rs` | Katmanlı pencereler için küçük 2B çizici (yuvarlak kutu, gölge, GDI yazı) |
| `settings_win.rs` | Ayarlar penceresi |
| `state.rs` | Paylaşılan durum ve HKCU ayarları |
| `media.rs` / `lyrics.rs` | Çalan şarkı (Windows medya oturumu) ve lrclib.net sözleri |
| `audio.rs` | Bilgisayar ve şarkı uygulamasının ses seviyesi |
| `extras.rs` | Sayaç, pano geçmişi, notlar, takvim (iCal), hava durumu |
| `todo.rs` | Yapılacaklar: tarih ayrıştırma, kayıt, zamanı gelince bildirim |
| `taskbar.rs` | Rafa kalkan Tepe görev çubuğu (kapalı; eski sürümün gizlediği çubuğu geri getirir) |
| `usage.rs` | Claude Code kullanımı (yerel kayıtlardan) |
| `football.rs` | Skorlar, maç ayrıntısı, takım sayfası, gol efekti |
| `tools.rs` | Araçlar sekmesi (uyanık tut, renk, hesap makinesi, kronometre, ses kaydı) |
| `gemini.rs` / `voice.rs` / `input.rs` | Nova: Gemini, ses tanıma ve okuma, yazı kutusu |
| `battery.rs` / `hid.rs` | Kablosuz cihaz pilleri (HID ve Bluetooth) |
| `claude.rs` | Claude Code hook'ları ve oturum durumu |
| `sysmon.rs` | CPU, GPU, RAM, disk, ağ |
| `install.rs` | Tek dosyadan kurulum ve güncelleme |
| `crash.rs` | Çökme kaydı (`%LOCALAPPDATA%\Tepe\cokme.txt`) |

### Hata ayıklama

- `TEPE_PREVIEW=home|music|claude|gemini|timer|calendar|clipboard|notes|tools|tools2|mixer|games|ai|football|match|team|system|devices`: ada o sekmede açık başlar (`match`/`team`: listedeki ilk biten maç ve ev sahibi takım).
- `TEPE_GOAL=1`: 3 sn sonra gol efektini oynatır.
- `TEPE_SETTINGS_PAGE=0..6`: ayarlar o sayfada açılır.
- `TEPE_ASK="soru"`: açılışta Nova'ya soru gönderir.
- `TEPE_GESTURE=0..10`: göz animasyonlarından birini tekrarlar.
- `TEPE_HOOK_LOG=<dosya>`: hook verisini dosyaya yazar.
- `TEPE_NO_INSTALL=1`: exe kendini kurmaz.

## Claude Code bağlantısı

Ayarlar › Claude Code › **Claude Code'a bağla**, `~/.claude/settings.json` dosyasına `tepe.exe hook` komutunu **async** hook olarak ekler (önce yedek alır). Hook'lar Claude Code'a hiçbir şey geri yazmaz. Exe taşınırsa Tepe açılışta hook yolunu kendisi günceller.

## Pil protokolleri

- Razer: OpenRazer'ın 90 baytlık feature report'u (sınıf 0x07, komut 0x80/0x84).
- SteelSeries Apex Pro Mini: 0xFFC1 koleksiyonunun input report'u (`00 12 VV`), BatteryHub projesinden.
- HyperX Cloud III Wireless: 0xFF13 koleksiyonuna `66 89` output report'u, yanıtın 4. baytı.
- Bluetooth: Windows'un aygıt özelliği `{104EA319-6EE2-4701-BD47-8DDBF425BBE5},2`.

<div align="center">

<img src="assets/tepe.png" width="96" alt="Tepe logosu">

# Tepe

**Windows için ekranın tepesinde duran küçük kişisel asistan: Nova.**

Müzik, hava, takvim, canlı skorlar, yapılacaklar ve Claude Code durumu, hepsi ekranın üstündeki tek bir adada.

[![Son sürüm](https://img.shields.io/github/v/release/onurkarakoyun/tepe?label=s%C3%BCr%C3%BCm&color=F7B08C)](https://github.com/onurkarakoyun/tepe/releases/latest)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?logo=windows)
![Rust](https://img.shields.io/badge/Rust-saf%20Win32-B7410E?logo=rust)
![Bellek](https://img.shields.io/badge/bellek-~10%20MB-5BD68A)

### [⬇ tepe.exe'yi indir](https://github.com/onurkarakoyun/tepe/releases/latest/download/tepe.exe)

<img src="assets/screens/home.png" width="600" alt="Tepe: Genel sekmesi">

</div>

## İçindekiler

- [Ekran görüntüleri](#ekran-görüntüleri)
- [Kurulum](#kurulum)
- [İlk ayarlar](#ilk-ayarlar)
- [Güncelleme ve kaldırma](#güncelleme-ve-kaldırma)
- [Neler var](#neler-var)
- [Kısayollar](#kısayollar)
- [Sorun giderme](#sorun-giderme)
- [Geliştirme](#geliştirme)

## Ekran görüntüleri

| Hava · saatlik | Hava · 7 gün |
|---|---|
| <img src="assets/screens/weather.png" alt="Hava, saatlik"> | <img src="assets/screens/weather2.png" alt="Hava, 7 gün"> |
| **Futbol** | **Yapılacaklar** |
| <img src="assets/screens/football.png" alt="Futbol"> | <img src="assets/screens/todo.png" alt="Yapılacaklar"> |
| **Araçlar** | **Genel** |
| <img src="assets/screens/tools.png" alt="Araçlar"> | <img src="assets/screens/home.png" alt="Genel"> |

## Kurulum

Kurulum programı yok; tek bir `tepe.exe` var. Windows 11, 64 bit. (Windows 10'da da çalışır ama Segoe Fluent simgeleri olmadığı için bazı simgeler boş görünür.)

1. **İndir:** [Releases](https://github.com/onurkarakoyun/tepe/releases/latest) sayfasından en son `tepe.exe`'yi indir.
2. **Çalıştır:** indirdiğin dosyaya çift tıkla.
   - Windows SmartScreen *"Windows bilgisayarınızı korudu"* derse **Ek bilgi › Yine de çalıştır**'a bas. Exe imzalı olmadığı için bu uyarı çıkar.
3. **Kendini kurar:** Tepe kendini `%LOCALAPPDATA%\Programs\Tepe\` klasörüne kopyalar, Masaüstü ve Başlat menüsüne **Tepe** kısayolu ekler ve oradan açılır. İndirdiğin dosyayı artık silebilirsin.
4. **Ada belirir:** ekranın üst ortasında küçük siyah bir çentik görürsün. Üzerine gelince açılır; sekmeler alttaki çubuktadır.
5. **Windows ile başlat:** Ayarlar › Genel › *Windows ile başlat*. Tepe, oturum açılınca hemen çalışan bir Görev Zamanlayıcı görevi kurar (yönetici izni gerekmez).

Ayarları açmak için: adadaki dişli simgesi, görev çubuğu bildirim alanındaki Tepe simgesi ya da Tepe'yi ikinci kez çalıştırmak.

## İlk ayarlar

Hepsi isteğe bağlı; Tepe bunlar olmadan da çalışır.

| Ne | Nerede | Nasıl |
|---|---|---|
| **Nova (Gemini)** | Ayarlar › Asistan | [Google AI Studio](https://aistudio.google.com/apikey)'dan ücretsiz bir API anahtarı al, *Anahtar ekle*'ye yapıştır. Anahtar Windows'un şifrelemesiyle (DPAPI) yalnız senin hesabında saklanır. |
| **Takvim** | Ayarlar › Takvim | Google Takvim › Ayarlar › soldan takvimi seç › *iCal biçimindeki gizli adres*'i kopyala, *Takvim ekle*. Her takvim için tekrarla. Türkiye resmî tatilleri ayrıca açılabilir. |
| **Futbol** | Ayarlar › Futbol | Ligleri seç, favori takımlarını ekle (ör. *Galatasaray*). Anahtar gerekmez. *Gol efektini dene* ile örnek bir gol oynatılır. |
| **Claude Code** | Ayarlar › Claude Code | *Claude Code'a bağla*, `~/.claude/settings.json`'a async bir hook ekler (önce yedek alır). Claude çalışırken adanın kenarı renklenir. |
| **Düzen** | Ayarlar › Düzen / Araçlar | Sekmeleri gizle, Genel kartlarını ▲/▼ ile sırala ve boyutla, araçları sırala. Ayarlar açıkken ada açık kalır, değişiklik anında görünür. |
| **Dil** | Ayarlar › Görünüm › Dil | *Türkçe* ya da *English*. Arayüz anında değişir; English seçilince Nova da İngilizce cevap verir ve İngilizce ses kullanır. |

## Güncelleme ve kaldırma

- **Güncelle:** Ayarlar › Genel › *Güncellemeleri denetle*. Yeni sürüm varsa düğme *Güncelle* olur; basınca Tepe son `tepe.exe`'yi indirir, kendini kapatıp yenisiyle açılır. Tepe ayrıca açılıştan bir dakika sonra ve günde iki kez kendisi bakar, yeni sürüm çıkınca bildirim gönderir. Ayarlar, Gemini anahtarı, takvimler, notlar ve yapılacaklar korunur.
  - Depo gizliyken güncelleme [GitHub CLI](https://cli.github.com) (`gh auth login` yapılmış) üzerinden indirilir; depo herkese açıksa gerek yoktur.
  - Elle de olur: yeni `tepe.exe`'yi indirip çift tıkla.
- **Kaldır:** Ayarlar › Genel › *Windows ile başlat*'ı kapat, sonra *Çıkış*. Ardından `%LOCALAPPDATA%\Programs\Tepe` klasörünü ve Masaüstü/Başlat menüsündeki kısayolları sil. Ayarları da silmek istersen: `HKCU\Software\Tepe` kayıt defteri anahtarı ve `%APPDATA%\Tepe` klasörü.

## Neler var

**Ada.** Ekranın üst kenarına yapışık çentik, içinde Nova'nın iki gözü. Müzikte sallanır, Claude çalışırken bakınır, arada göz kırpar. Üzerine gelince açılır; küçükken tıklamalar arkasına geçer. Başlıkta tarih, hava, bilgisayarın sesi ve saat.

**Sekmeler.**

| Sekme | İçinde |
|---|---|
| Genel | Büyük saat, selam ve gün; seçtiğin kartlar (müzik, Claude, Nova, takvim, hava, futbol, sistem, piller, sayaç, bildirimler, yapılacaklar) |
| Müzik | Kapak, kontroller, şarkının kendi sesi, sürüklenebilir zaman çizelgesi, zamanlı sözler |
| Claude | Claude Code oturumu: adımlar, izin istekleri; boştayken 5 saatlik ve haftalık kullanım |
| Nova | Gemini ile yazılı ve sesli sohbet |
| Sayaç | 5/15/25/50 dk odak sayacı |
| Takvim | Aylık görünüm, birden çok Google/iCloud takvimi, Türkiye tatilleri |
| Pano | Yazı ve resim geçmişi |
| Notlar | Hızlı notlar |
| Araçlar | Uyanık tut, ekran görüntüsü, renk seçici, hesap makinesi, kronometre, ses kaydı, ekran kaydı, ping, çeviri, AI işlemleri, ses karıştırıcı, oyun kütüphanesi |
| Futbol | Lige göre gruplu canlı skorlar, Tümü/Canlı/Favoriler; maç sayfası (özet, istatistik, ilk 11 sahada), takım sayfası (tüm turnuvalar) |
| Bildirim | Goller, kartlar, ilk 11'ler, Claude, sayaç ve yapılacaklar |
| Sistem | CPU, GPU, VRAM, RAM, disk, ağ |
| Cihazlar | Kablosuz kulaklık, klavye, fare pilleri (Razer, SteelSeries, HyperX, Bluetooth) |
| Hava | Hissedilen, nem, rüzgâr, UV, gün doğumu/batımı; 24 saatlik ve 7 günlük tahmin |
| Yapılacak | Tarihli ya da tarihsiz liste; yazıp Enter'a basınca tarih (Bugün, Yarın, ‹ gün ›) ve saat (‹ saat › : ‹ dakika ›, 09:00 · 12:00 · 18:00) tıklayarak seçilir, zamanı gelince bildirim gelir |

**Diğerleri.** Görev çubuğunda çalan şarkı ve pil şeridi; tam ekran oyun ya da video açıkken gizlenip durma; gol olunca ada küçükken bile açılan gol efekti; vurgu rengi, ada boyutu, hangi ekranda gösterileceği.

## Kısayollar

| Kısayol | İş |
|---|---|
| `Ctrl+Alt+G` | Nova'ya yazarak sor |
| `Ctrl+Alt+Space` | Nova'ya sesle sor |
| `Ctrl+Alt+C` | Uyanık tut |
| `Ctrl+Alt+S` | Ekran görüntüsü |
| `Ctrl+Alt+P` | Renk seçici |
| `Ctrl+Alt+K` | Hesap makinesi |
| `Ctrl+Alt+R` | Ses kaydı (Belgeler › Tepe Ses Kayıtları) |
| `Ctrl+Alt+N` | Adayı açık sabitle |

## Sorun giderme

- **Ada görünmüyor:** tam ekran bir oyun ya da video açıksa Tepe gizlenir (Ayarlar › Genel › *Oyunlarda gizlen*). Bildirim alanındaki simgeden ayarları açabilirsin.
- **Açılışta geç başlıyor:** Ayarlar › Genel › *Windows ile başlat*'ı kapatıp yeniden aç; eski sürümlerden kalan Run kaydı oturum açma görevine çevrilir.
- **Ayarlar kayboldu gibi:** Tepe'yi paketli (Microsoft Store/MSIX) bir uygulamanın içinden başlatırsan o uygulamanın özel kayıt defteri kopyasına yazar. Tepe 0.7.2'den beri bunu fark edip kendini normal yoldan yeniden açar.
- **Çöktü:** Windows onu yeniden başlatır; nerede çöktüğü `%LOCALAPPDATA%\Tepe\cokme.txt`'ye yazılır. Bu dosyayla bir [issue](https://github.com/onurkarakoyun/tepe/issues) açabilirsin.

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
| `i18n.rs` | Arayüz dili: Türkçe metinleri İngilizceye çeviren tablo ve kalıplar, gün/ay adları |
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
| `update.rs` | GitHub Releases'tan güncelleme denetimi ve kurulumu |
| `crash.rs` | Çökme kaydı (`%LOCALAPPDATA%\Tepe\cokme.txt`) |

### Hata ayıklama

- `TEPE_PREVIEW=home|music|claude|gemini|timer|calendar|clipboard|notes|tools|tools2|mixer|games|ai|football|match|team|lineup|notifs|weather|weather2|todo|system|devices`: ada o sekmede açık başlar (`match`/`team`: listedeki ilk biten maç ve ev sahibi takım).
- `TEPE_GOAL=1`: 3 sn sonra gol efektini oynatır.
- `TEPE_SETTINGS_PAGE=0..9`: ayarlar o sayfada açılır.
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

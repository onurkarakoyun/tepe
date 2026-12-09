<div align="center">

<img src="assets/tepe.png" width="96" alt="Tepe logosu">

# Tepe

**Windows için ekranın tepesinde yaşayan, camdan bir ada.**

Çalan şarkı, Claude Code, takvim, canlı skorlar, yapılacaklar, hava ve küçük araçlar. Hepsi ekranın üst ortasında, fareyi götürünce açılan tek bir adada. Pencere değiştirmeden, sekme açmadan bir bakışta.

[![Son sürüm](https://img.shields.io/github/v/release/onurkarakoyun/tepe?label=s%C3%BCr%C3%BCm&color=F7B08C)](https://github.com/onurkarakoyun/tepe/releases/latest)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?logo=windows)
![Rust](https://img.shields.io/badge/Rust-saf%20Win32-B7410E?logo=rust)
![Bellek](https://img.shields.io/badge/bellek-~22%20MB-5BD68A)

### [⬇ tepe.exe'yi indir](https://github.com/onurkarakoyun/tepe/releases/latest/download/tepe.exe)

<img src="assets/screens/home.png" width="700" alt="Tepe: Genel sekmesi">

</div>

## Tepe ne işe yarar?

Gün içinde sürekli küçük şeylere bakarız: hangi şarkı çalıyor, Claude bitti mi, izin mi bekliyor, sıradaki ders ne zaman, maç kaç kaç, şarj ne durumda. Her biri için bir pencere açmak, sekme aramak ya da telefona uzanmak akışı böler.

Tepe bunları tek yere toplar. Ekranın üstünde, kapalıyken neredeyse görünmeyen küçük bir çentik durur. Fareyi götürünce açılır, çekince kapanır. Önemli bir şey olduğunda (Claude izin istediğinde, gol olduğunda, bir yapılacağın zamanı geldiğinde) kendisi açılıp haber verir.

- **Hafif:** saf Rust ve Win32. Tarayıcı, Electron ya da .NET yok. Tek bir ~1,3 MB exe. Ortalama ~22 MB bellek (paylaşılan Windows kitaplıklarıyla birlikte çalışma kümesi ~55 MB) ve boştayken %0,2 civarı işlemci.
- **Kurulum yok:** exe'yi çalıştırınca kendini kurar, güncellemeleri kendisi indirir.
- **Verin sende:** ayarlar, notlar, yapılacaklar ve takvim bilgisayarında kalır. Tepe'nin bir sunucusu ya da hesabı yok.

## İçindekiler

- [Görünüm](#görünüm)
- [Sekmeler](#sekmeler)
- [Araçlar](#araçlar)
- [Claude Code ile çalışmak](#claude-code-ile-çalışmak)
- [Kurulum](#kurulum)
- [İlk ayarlar](#ilk-ayarlar)
- [Kısayollar](#kısayollar)
- [Güncelleme ve kaldırma](#güncelleme-ve-kaldırma)
- [Sorun giderme](#sorun-giderme)
- [Geliştirme](#geliştirme)

## Görünüm

**Camdan ada.** Ada, arkasındaki ekranı canlı olarak alıp buzlu cam gibi bulanıklaştırır, kenarlarında mercek gibi büker. Kenarda ince bir ışık çizgisi, altta sıcak bir yansıma var. Arkadaki pencere değiştikçe ada da anında değişir.

**Sıvı cam hareketler.** Seçili sekme bir sekmeden ötekine yayla kayar. Yolda cam bir merceğe dönüşüp altından geçtiği simgeleri büyütür, varınca yerine oturur. Aynı hareket her yerde var:
- Gün/Ay, Tümü/Canlı/Favoriler gibi seçicilerde seçim kayarak gider.
- Anahtarların topuzu geçerken merceğe şişer.
- Kaydırıcı tutamağı basılı tutulunca rayı büken geniş bir merceğe açılır.
- Butonlar fare üstüne gelince ve basınca hafifçe şişer.
- Sekme içindeki sayfalar kayarak gelir.

**Nova.** Adanın içindeki iki göz, Tepe'nin maskotu. Müzik çalarken sallanır, Claude çalışırken etrafa bakınır, arada göz kırpar.

**Görev çubuğu şeridi.** Görev çubuğunun yanında çalan şarkının kapağı ve kablosuz cihazların ince pil çizgileri durur. Şarjdayken yeşil, yarıdaysa sarı, doluysa beyaz, azaldıkça kırmızı. Pil düşünce iki aşamada uyarır.

Tam ekran bir oyun ya da video açıldığında Tepe kendiliğinden gizlenir.

<details open>
<summary><b>Ekran görüntüleri</b></summary>

| Genel | Müzik |
|---|---|
| <img src="assets/screens/home.png" alt="Genel"> | <img src="assets/screens/music.png" alt="Müzik"> |
| **Claude** | **Ajanda** |
| <img src="assets/screens/claude.png" alt="Claude"> | <img src="assets/screens/calendar.png" alt="Ajanda"> |
| **Futbol** | **Maç sayfası** |
| <img src="assets/screens/football.png" alt="Futbol"> | <img src="assets/screens/match.png" alt="Maç sayfası"> |
| **Hava · saatlik** | **Hava · 7 gün** |
| <img src="assets/screens/weather.png" alt="Hava, saatlik"> | <img src="assets/screens/weather2.png" alt="Hava, 7 gün"> |
| **Araçlar** | **Modlar** |
| <img src="assets/screens/tools.png" alt="Araçlar"> | <img src="assets/screens/modes.png" alt="Modlar"> |
| **Odak** | **Raf** |
| <img src="assets/screens/timer.png" alt="Odak"> | <img src="assets/screens/tray.png" alt="Raf"> |
| **Sistem** | **Cihazlar** |
| <img src="assets/screens/system.png" alt="Sistem"> | <img src="assets/screens/devices.png" alt="Cihazlar"> |
| **Yapılacak** | |
| <img src="assets/screens/todo.png" alt="Yapılacak"> | |

</details>

## Sekmeler

Sekmeler adanın altındaki çubukta. İstemediklerini Ayarlar › Düzen'den gizleyebilirsin.

| Sekme | Ne gösterir |
|---|---|
| **Genel** | Bir bakışta gün: Claude'un bugünkü işi, çalan şarkı, açık yapılacaklar ve sıradaki takvim etkinliği. Kartlar sayılarına göre kendi genişliğini ayarlar. Başlıktaki saate tıklayınca yazı tipi, boyutu ve rengi seçilebilen büyük bir saate döner. |
| **Müzik** | Spotify, tarayıcı ya da Windows'a şarkı bildiren her uygulama: kapak, oynat/duraklat/ileri/geri, sürüklenebilir zaman çizelgesi, şarkının kendi ses seviyesi ve zamanlı sözler. |
| **Claude** | Açık Claude Code oturumları: ne yaptığı (okuyor, düzenliyor, test ediyor), son adımları, değişen satırlar. Boşken 5 saatlik ve haftalık kullanım limitleri. |
| **Odak** | Cetvelden süre seçilen odak sayacı. Bitince bildirim gönderir. |
| **Ajanda** | Günün etkinlikleri zaman çizgisinde, Gün/Ay görünümü. Birden çok Google/iCloud takvimi (iCal), Türkiye resmî tatilleri ve yerel bir takvim dosyası. |
| **Pano** | Kopyaladığın yazı ve resimlerin geçmişi. Tıklayınca yeniden kopyalanır. |
| **Notlar** | Hızlı not defteri. |
| **Futbol** | Lige göre gruplanmış canlı skorlar, Tümü/Canlı/Favoriler. Maç sayfası (özet, istatistik, sahada ilk 11) ve takım sayfası. Favori takımın gol atınca ada kapalıyken bile takım logolarıyla büyük bir gol efekti çıkar. |
| **Bildirim** | Tepe'nin sana söylediği her şey sırayla: goller, kartlar, ilk 11'ler, Claude, sayaç, yapılacaklar. |
| **Sistem** | CPU, GPU, VRAM, RAM, disk ve ağ kullanımı. |
| **Cihazlar** | Kablosuz kulaklık, klavye ve fare pilleri (Razer, SteelSeries, HyperX, Bluetooth). |
| **Hava** | Hissedilen sıcaklık, nem, rüzgâr, UV, gün doğumu ve batımı. Saatlik ve 7 günlük tahmin. |
| **Yapılacak** | Tarihli ya da tarihsiz liste. Yazıp Enter'a basınca tarih (Bugün, Yarın, ‹ gün ›) ve saat seçilir, zamanı gelince bildirim gelir. |
| **Raf** | Adanın üstüne bırakılan dosyalar burada bekler. Sonra sürükleyip istediğin yere bırakır, kopyalar ya da taşırsın. Dosyalar yerinden oynamaz, yalnızca yolları tutulur. İstersen İndirilenler'e gelen dosyalar da kendiliğinden rafa düşer. |
| **Modlar** | İş, Ders, Uyku ve Oyun profilleri. Her birinin bir odak süresi ve üç anahtarı var: dikkat dağıtanları (Windows bildirimlerini) engelle, bana yalnızca Claude ulaşsın, müziğim çalmaya devam etsin. Başlat'a basınca uygulanır, süre bitince ya da Bitir'e basınca her şey eski haline döner. |

## Araçlar

Araçlar sekmesindeki küçük işler. Bir kısmının kısayolu da var.

| Araç | Ne yapar |
|---|---|
| **Uyanık tut** | Bilgisayarın ve ekranın uyumasını engeller. Tekrar basınca normale döner. `Ctrl+Alt+C` |
| **Ekran görüntüsü** | Windows'un ekran alıntısı aracını açar: bölge, pencere ya da tam ekran. `Ctrl+Alt+S` |
| **Renk seçici** | Farenin altındaki rengi `#RRGGBB` olarak panoya kopyalar. `Ctrl+Alt+P` |
| **Hesap makinesi** | Adada açılan tek satırlık hesap, Türkçe yazımla (`1,5 × 2`), parantez ve yüzde dahil. Sonuç panoya kopyalanır. `Ctrl+Alt+K` |
| **Kronometre** | Başlat, durdur, sıfırla. |
| **Ses kaydı** | Mikrofondan kayıt alır, Belgeler › Tepe Ses Kayıtları'na kaydeder. `Ctrl+Alt+R` |
| **Ekran kaydı** | Öndeki pencereyi Xbox Game Bar'ın kaydedicisiyle kaydeder (Win+Alt+R). |
| **Ping** | 1.1.1.1'e iki saniyede bir ping atıp internet gecikmesini gösterir. |
| **Ses karıştırıcı** | Açık her uygulamanın sesi ayrı ayrı, sessize alma dahil. |
| **Oyun kütüphanesi** | Steam ve Epic'te kurulu oyunlar. Tıklayınca kendi başlatıcısıyla açılır. |
| **Adayı sabitle** | Ada fareyi çekince kapanmasın, açık kalsın. `Ctrl+Alt+N` |
| **Panoyu temizle** | Pano geçmişini siler. |

## Claude Code ile çalışmak

Tepe, [Claude Code](https://claude.com/claude-code) ile birlikte çalışmak için yapıldı. Bağlandığında (Ayarlar › Claude Code › *Claude Code'a bağla*):

- **Ne yaptığını görürsün.** Claude çalışırken adanın kenarı renklenir. Claude sekmesinde hangi projede ne yaptığını (okuyor, düzenliyor, komut çalıştırıyor, test ediyor) ve değişen satırları görürsün.
- **İzni adadan verirsin.** Claude bir şey için izin istediğinde ada kendiliğinden açılır: hangi projede, hangi aracın ne yapacağı yazar, altında **İzin ver** ve **Reddet** durur. 30 saniye içinde cevap vermezsen Tepe çekilir ve Claude kendi onay penceresiyle sorar. Hiçbir şey kendiliğinden onaylanmaz.
- **Bitince haber alırsın.** İş bitince bildirim gelir, "bugünkü iş" sayacı artar.
- **Limitleri görürsün.** 5 saatlik ve haftalık kullanım yüzdeleri ve ne zaman yenileneceği. Claude Code'a terminalden giriş yaptıysan (`claude`, ardından `/login`) değerler doğrudan Anthropic'ten okunur. Giriş yoksa yerel kayıtlardan tahmin edilir ve "TAHMİNİ" diye işaretlenir.

Nasıl bağlanır: Tepe, `~/.claude/settings.json` dosyasına kendi hook'larını ekler (önce yedek alır, diğer ayarlarına dokunmaz). Durumu bildiren hook'lar **async** çalışır ve Claude'u hiç bekletmez. Yalnızca izin hook'u adadan gelecek cevabı en fazla 30 saniye bekler.

Güvenlik: İzin isteği yalnızca bilgisayar içindeki yerel bir boruyla (named pipe) iletilir. Hook yalnızca kurulu Tepe'nin kendisiyle konuşur; başka bir program araya girip senin yerine onay veremez. Limit sorgusunda Claude Code'un giriş anahtarı yalnızca Anthropic'in sunucusuna (`api.anthropic.com`) gider. Kaydedilmez, başka bir yere gönderilmez.

## Kurulum

Kurulum programı yok, tek bir `tepe.exe` var. Windows 11, 64 bit. (Windows 10'da da çalışır, ama Segoe Fluent simgeleri olmadığı için bazı simgeler boş görünür.)

1. **İndir:** [Releases](https://github.com/onurkarakoyun/tepe/releases/latest) sayfasından en son `tepe.exe`'yi indir.
2. **Çalıştır:** indirdiğin dosyaya çift tıkla.
   - Windows SmartScreen *"Windows bilgisayarınızı korudu"* derse **Ek bilgi › Yine de çalıştır**'a bas. Exe imzalı olmadığı için bu uyarı çıkar.
3. **Kendini kurar:** Tepe kendini `%LOCALAPPDATA%\Programs\Tepe\` klasörüne kopyalar, Masaüstü ve Başlat menüsüne **Tepe** kısayolu ekler ve oradan açılır. İndirdiğin dosyayı artık silebilirsin.
4. **Ada belirir:** ekranın üst ortasında küçük bir çentik görürsün. Üzerine gelince açılır, sekmeler alttaki çubuktadır.
5. **Windows ile başlat:** Ayarlar › Genel › *Windows ile başlat*. Tepe, oturum açılınca çalışan bir Görev Zamanlayıcı görevi kurar (yönetici izni gerekmez).

Ayarları açmak için: adanın sağ üstündeki •••, bildirim alanındaki Tepe simgesi ya da Tepe'yi ikinci kez çalıştırmak.

## İlk ayarlar

Hepsi isteğe bağlı, Tepe bunlar olmadan da çalışır.

| Ne | Nerede | Nasıl |
|---|---|---|
| **Takvim** | Ayarlar › Takvim | Google Takvim › Ayarlar › soldan takvimi seç › *iCal biçimindeki gizli adres*'i kopyala, *Takvim ekle*. Her takvim için tekrarla. Türkiye resmî tatilleri ayrıca açılabilir. |
| **Futbol** | Ayarlar › Futbol | Ligleri seç, favori takımlarını ekle (ör. *Galatasaray*). Anahtar gerekmez. *Gol efektini dene* ile örnek bir gol oynatılır. |
| **Claude Code** | Ayarlar › Claude Code | *Claude Code'a bağla*. Ayrıntısı [yukarıda](#claude-code-ile-çalışmak). |
| **Görünüm** | Ayarlar › Görünüm | Cam görünüm, vurgu rengi, ada boyutu, hangi ekranda gösterileceği, dil (Türkçe / English). |
| **Düzen** | Ayarlar › Düzen | Sekmeleri gizle, sırala. Ayarlar açıkken ada açık kalır, değişiklik anında görünür. |

## Kısayollar

| Kısayol | İş |
|---|---|
| `Ctrl+Alt+C` | Uyanık tut |
| `Ctrl+Alt+S` | Ekran görüntüsü |
| `Ctrl+Alt+P` | Renk seçici |
| `Ctrl+Alt+K` | Hesap makinesi |
| `Ctrl+Alt+R` | Ses kaydı |
| `Ctrl+Alt+N` | Adayı açık sabitle |
| Orta tık | Sonraki şarkı |

## Güncelleme ve kaldırma

- **Güncelle:** Tepe açılıştan bir dakika sonra ve günde iki kez yeni sürüme kendisi bakar, çıkınca bildirim gönderir. Ayarlar › Genel › *Güncellemeleri denetle* ile elle de bakabilirsin. Yeni sürüm varsa düğme *Güncelle* olur. Basınca Tepe son `tepe.exe`'yi indirir, kendini kapatıp yenisiyle açılır. Ayarlar, takvimler, notlar ve yapılacaklar korunur.
- **Kaldır:** Ayarlar › Genel › *Windows ile başlat*'ı kapat, Ayarlar › Claude Code'dan bağlantıyı kaldır, sonra *Çıkış*. Ardından `%LOCALAPPDATA%\Programs\Tepe` klasörünü ve kısayolları sil. Ayarları da silmek istersen: `HKCU\Software\Tepe` kayıt defteri anahtarı ve `%APPDATA%\Tepe` klasörü.

## Sorun giderme

- **Ada görünmüyor:** tam ekran bir oyun ya da video açıksa Tepe gizlenir (Ayarlar › Genel › *Oyunlarda gizlen*). Bildirim alanındaki simgeden ayarları açabilirsin.
- **Claude limitleri "TAHMİNİ" yazıyor:** Claude Code'a terminalden giriş yapılmamış. Bir terminalde `claude` yazıp `/login` ile giriş yap. Birkaç dakika içinde gerçek değerler gelir.
- **Yapılacaklar ya da ayarlar kayboldu gibi:** Tepe'yi paketli (Microsoft Store/MSIX) bir uygulamanın içinden başlatırsan Windows onu o uygulamanın özel bir kopyasına yazdırır. Tepe bunu fark edip kendini normal yoldan yeniden açar, o kopyada kalanları da açılışta asıl dosyalarla birleştirir.
- **Çöktü:** Windows onu yeniden başlatır. Nerede çöktüğü `%LOCALAPPDATA%\Tepe\cokme.txt`'ye yazılır. Bu dosyayla bir [issue](https://github.com/onurkarakoyun/tepe/issues) açabilirsin.

## Geliştirme

Gerekenler: [Rust](https://rustup.rs) (stable, `x86_64-pc-windows-msvc`) ve Visual Studio Build Tools'tan **C++ ile masaüstü geliştirme** (MSVC bağlayıcısı ve Windows SDK; `rc.exe` logoyu exe'ye gömer).

```powershell
git clone https://github.com/onurkarakoyun/tepe
cd tepe
cargo build --release
.\target\release\tepe.exe
```

`target` içinden çalışan derlemeler kendini kurmaz, açılış görevine ve Claude hook'larına dokunmaz. Böylece kurulu sürümü bozmadan denenebilir (aynı anda yalnızca bir Tepe çalışır, önce kurulu olanı kapat). Testler: `cargo test`.

Yeni sürüm yayınlamak: `Cargo.toml`'daki sürümü artır, `git tag v0.x.y`, `git push origin main v0.x.y`. GitHub Actions exe'yi derleyip Releases'a ekler.

### Kod haritası

| Dosya | Ne yapar |
|---|---|
| `main.rs` | Giriş. `tepe.exe hook`, `permit` ve `statusline` Claude Code için çalışır |
| `overlay.rs` | Ada ve şerit pencereleri, sekmeler, çizim, fare, kısayollar |
| `neo.rs` | Yeni görünümün sekme sayfaları (Genel, Müzik, Claude, Ajanda, Raf, Modlar…) |
| `motion.rs` | Yaylar, kayan seçim merceği, anahtar ve buton hareketleri |
| `canvas.rs` | Katmanlı pencereler için 2B çizici: yuvarlak kutu, gölge, cam kırılması, mercek, GDI yazı |
| `glass.rs` | Adanın arkasındaki ekranı canlı alıp buzlu cama çevirir |
| `settings_win.rs` | Ayarlar penceresi |
| `state.rs` | Paylaşılan durum, HKCU ayarları, paketli uygulama kopyalarının birleştirilmesi |
| `media.rs` / `lyrics.rs` | Çalan şarkı (Windows medya oturumu) ve lrclib.net sözleri |
| `audio.rs` | Bilgisayarın ve uygulamaların ses seviyesi |
| `extras.rs` | Sayaç, pano geçmişi, notlar, takvim (iCal), hava durumu |
| `todo.rs` | Yapılacaklar: kayıt, zamanı gelince bildirim |
| `shelf.rs` | Raf |
| `modes.rs` | Modlar: İş, Ders, Uyku, Oyun |
| `notifs.rs` | Bildirim geçmişi |
| `football.rs` | Skorlar, maç ayrıntısı, takım sayfası, gol efekti |
| `games.rs` | Steam ve Epic oyun kütüphanesi |
| `tools.rs` | Araçlar (uyanık tut, renk, hesap makinesi, kronometre, ses kaydı) |
| `claude.rs` | Claude Code hook'ları ve oturum durumu |
| `permit.rs` | Claude izin isteklerini adadan cevaplama (yerel boru) |
| `usage.rs` | Claude limitleri: Anthropic'ten ya da yerel kayıtlardan tahmin |
| `taskbar.rs` | Görev çubuğu şeridi |
| `battery.rs` / `hid.rs` | Kablosuz cihaz pilleri (HID ve Bluetooth) |
| `sysmon.rs` | CPU, GPU, RAM, disk, ağ |
| `http.rs` | WinHTTP ile küçük HTTP istemcisi |
| `i18n.rs` | Arayüz dili (Türkçe / English) |
| `input.rs` | Not, yapılacak, hesap ve ayar kutuları için tek satırlık yazı kutusu |
| `install.rs` / `update.rs` | Tek dosyadan kurulum, GitHub Releases'tan güncelleme |
| `crash.rs` | Çökme kaydı |

### Hata ayıklama

- `TEPE_PREVIEW=home|music|claude|timer|calendar|clipboard|notes|tools|tools2|mixer|games|football|match|team|lineup|notifs|weather|weather2|todo|tray|modes|system|devices`: ada o sekmede açık başlar.
- `TEPE_GOAL=1`: 3 sn sonra gol efektini oynatır.
- `TEPE_SETTINGS_PAGE=0..9`: ayarlar o sayfada açılır.
- `TEPE_GESTURE=0..10`: göz animasyonlarından birini tekrarlar.
- `TEPE_HOOK_LOG=<dosya>`: hook verisini ve izin hook'unun neden cevap vermediğini dosyaya yazar.
- `TEPE_NO_INSTALL=1`: exe kendini kurmaz.

### Pil protokolleri

- Razer: OpenRazer'ın 90 baytlık feature report'u (sınıf 0x07, komut 0x80/0x84).
- SteelSeries Apex Pro Mini: 0xFFC1 koleksiyonunun input report'u (`00 12 VV`), BatteryHub projesinden.
- HyperX Cloud III Wireless: 0xFF13 koleksiyonuna `66 89` output report'u, yanıtın 4. baytı.
- Bluetooth: Windows'un aygıt özelliği `{104EA319-6EE2-4701-BD47-8DDBF425BBE5},2`.

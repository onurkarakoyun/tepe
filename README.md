<div align="center">

<img src="assets/tepe.png" width="104" alt="Tepe">

# Tepe

### Windows için ekranın tepesinde yaşayan, camdan bir ada

Çalan şarkı, Claude Code, ajanda, canlı skorlar, yapılacaklar ve hava durumu.<br>
Hepsi ekranın üst ortasında, fareyi götürünce açılan tek bir adada.

[![Son sürüm](https://img.shields.io/github/v/release/onurkarakoyun/tepe?label=s%C3%BCr%C3%BCm&style=flat-square&color=F7B08C)](https://github.com/onurkarakoyun/tepe/releases/latest)
[![Derleme](https://img.shields.io/github/actions/workflow/status/onurkarakoyun/tepe/release.yml?style=flat-square&label=derleme)](https://github.com/onurkarakoyun/tepe/actions)
![Platform](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?style=flat-square&logo=windows)
![Rust](https://img.shields.io/badge/Rust-saf%20Win32-B7410E?style=flat-square&logo=rust)
![Boyut](https://img.shields.io/badge/exe-1%2C4%20MB-555?style=flat-square)
![Bellek](https://img.shields.io/badge/bellek-~22%20MB-5BD68A?style=flat-square)

<a href="https://github.com/onurkarakoyun/tepe/releases/latest/download/tepe.exe"><b>⬇&nbsp; tepe.exe'yi indir</b></a>
&nbsp;·&nbsp; <a href="#özellikler">Özellikler</a>
&nbsp;·&nbsp; <a href="#claude-code">Claude Code</a>
&nbsp;·&nbsp; <a href="#kurulum">Kurulum</a>
&nbsp;·&nbsp; <a href="#geliştirme">Geliştirme</a>

<br>

<img src="assets/screens/home.png" width="780" alt="Tepe, Genel sekmesi">

</div>

<br>

## Neden Tepe?

Gün boyunca küçük şeylere bakmak için işimizi bölüyoruz: hangi şarkı çalıyor, Claude bitti mi, izin mi bekliyor, sıradaki ders ne zaman, maç kaç kaç, kulaklığın şarjı ne durumda. Her biri ayrı bir pencere, ayrı bir sekme ya da telefona uzanmak demek.

Tepe bunları tek yere toplar. Kapalıyken ekranın üstünde neredeyse görünmeyen küçük bir çentiktir. Fareyi götürünce açılır, çekince kapanır. Önemli bir şey olduğunda (Claude izin istediğinde, favori takımın gol attığında, bir yapılacağın zamanı geldiğinde) kendisi açılıp haber verir.

<table>
<tr>
<td width="33%" valign="top">

**Hafif**<br>
Saf Rust ve Win32. Tarayıcı motoru, Electron ya da .NET yok. Tek bir 1,4 MB exe, ortalama ~22 MB bellek, boştayken %0,2 civarı işlemci.

</td>
<td width="33%" valign="top">

**Kurulumsuz**<br>
Exe'yi çalıştırınca kendini kurar, yönetici izni istemez. Yeni sürümleri kendisi bulur ve tek tıkla günceller.

</td>
<td width="33%" valign="top">

**Verin sende**<br>
Ayarlar, notlar, yapılacaklar ve takvimler bilgisayarında kalır. Tepe'nin sunucusu, hesabı ya da izleme kodu yok.

</td>
</tr>
</table>

## Özellikler

### Camdan ada

Ada arkasındaki ekranı canlı olarak alır, buzlu cam gibi bulanıklaştırır ve kenarlarında mercek gibi büker. Kenarda ince bir ışık çizgisi, altta sıcak bir yansıma durur. Arkadaki pencere değiştikçe ada da anında değişir.

Hareketler sıvı cam gibidir:
- Seçili sekme yayla kayar. Yolda bir merceğe dönüşüp altından geçtiği simgeleri büyütür, varınca yerine oturur.
- Gün/Ay ya da Tümü/Canlı/Favoriler gibi seçicilerde seçim kayarak gider.
- Anahtarların topuzu geçerken şişer, kaydırıcı tutamağı basılı tutulunca rayı büken bir merceğe açılır.
- Butonlar fare üstüne gelince ve basınca hafifçe şişer, sayfalar kayarak gelir.

Adanın içindeki iki göz Tepe'nin maskotu **Nova**'dır. Müzik çalarken sallanır, Claude çalışırken etrafa bakınır, arada göz kırpar.

### Sekmeler

| | Sekme | Ne yapar |
|:-:|---|---|
| 🏠 | **Genel** | Günün özeti: Claude'un bugünkü işi, çalan şarkı, açık yapılacaklar ve sıradaki etkinlik. Kartlar sayılarına göre genişliğini ayarlar. Saate tıklayınca yazı tipi ve rengi seçilebilen büyük bir saate döner. |
| ✳️ | **Claude** | Açık Claude Code oturumları, adımları ve değişen satırlar. Boşken 5 saatlik ve haftalık limitler. [Ayrıntılar ↓](#claude-code) |
| 🎵 | **Müzik** | Spotify, tarayıcı ya da Windows'a şarkı bildiren her uygulama: kapak, kontroller, sürüklenebilir zaman çizelgesi, şarkının kendi ses seviyesi, zamanlı sözler. |
| ⏱️ | **Odak** | Cetvelden süre seçilen odak sayacı. Bitince bildirim gönderir. |
| 📅 | **Ajanda** | Günün etkinlikleri zaman çizgisinde, Gün ve Ay görünümü. Birden çok Google/iCloud takvimi, Türkiye resmî tatilleri. |
| 📋 | **Pano** | Kopyalanan yazı ve resimlerin geçmişi. Tıklayınca yeniden kopyalanır. |
| ✅ | **Yapılacak** | Tarihli ya da tarihsiz liste. Yazıp Enter'a basınca gün ve saat seçilir, zamanı gelince hatırlatır. |
| 🗂️ | **Raf** | Adaya bırakılan dosyalar burada bekler, sonra istediğin yere sürüklenir. İndirilenler'e gelen dosyalar isteğe bağlı olarak kendiliğinden düşer. |
| 🌙 | **Modlar** | İş, Ders, Uyku ve Oyun profilleri. Her birinin bir odak süresi ve üç anahtarı var: bildirimleri engelle, yalnızca Claude ulaşsın, müzik çalmaya devam etsin. Bitince her şey eski haline döner. |
| ⚽ | **Futbol** | Lige göre canlı skorlar, maç sayfası (özet, istatistik, sahada ilk 11) ve takım sayfası. Favori takım gol atınca ada kapalıyken bile gol efekti çıkar. |
| ⛅ | **Hava** | Hissedilen sıcaklık, nem, rüzgâr, UV, gün doğumu ve batımı. Saatlik ve 7 günlük tahmin. |
| 💻 | **Sistem** | CPU, GPU, VRAM, RAM, disk ve ağ. |
| 🎧 | **Cihazlar** | Kablosuz kulaklık, klavye, fare ve kumanda pilleri: Razer, Logitech, SteelSeries, HyperX, Corsair, Xbox, PlayStation ve tüm Bluetooth cihazlar. |
| 🔔 | **Bildirim** | Tepe'nin söylediği her şey sırayla: goller, kartlar, Claude, sayaç, yapılacaklar. |
| 📝 | **Notlar** | Hızlı not defteri. |

İstemediğin sekmeleri Ayarlar › Düzen'den gizleyebilir, sırasını değiştirebilirsin.

### Gol bildirimi

Takip ettiğin bir takım gol attığında ada kapalıyken bile açılır: önce **GOOOL!**, ardından iki takımın logosuyla yeni skor. Kartlar, ilk 11'ler ve maç sonu da bildirim olarak gelir.

<p align="center"><img src="assets/screens/goal.png" width="780" alt="Gol bildirimi"></p>

### Görev çubuğu ve kısayollar

Görev çubuğunun yanında çalan şarkının kapağı ve kablosuz cihazların ince pil çizgileri durur. Şarjdayken yeşil, yarıdaysa sarı, azaldıkça kırmızıdır; pil düşünce iki aşamada uyarır. Tam ekran bir oyun ya da video açıldığında Tepe kendiliğinden gizlenir.

| Kısayol | İş |
|---|---|
| `Ctrl` `Alt` `N` | Adayı açık sabitle |
| `Ctrl` `Alt` `C` | Uyanık tut (bilgisayar ve ekran uyumaz) |
| `Ctrl` `Alt` `S` | Ekran alıntısı |
| `Ctrl` `Alt` `P` | Farenin altındaki rengi `#RRGGBB` olarak kopyala |
| `Ctrl` `Alt` `K` | Hesap makinesi (`1,5 × 2` gibi Türkçe yazım, sonuç panoya) |
| `Ctrl` `Alt` `R` | Ses kaydı (Belgeler › Tepe Ses Kayıtları) |
| Orta tık | Sonraki şarkı |

## Ekran görüntüleri

| Claude | Müzik |
|:-:|:-:|
| <img src="assets/screens/claude.png" alt="Claude"> | <img src="assets/screens/music.png" alt="Müzik"> |
| **Ajanda** | **Modlar** |
| <img src="assets/screens/calendar.png" alt="Ajanda"> | <img src="assets/screens/modes.png" alt="Modlar"> |
| **Futbol** | **Maç sayfası** |
| <img src="assets/screens/football.png" alt="Futbol"> | <img src="assets/screens/match.png" alt="Maç sayfası"> |
| **Hava · saatlik** | **Hava · 7 gün** |
| <img src="assets/screens/weather.png" alt="Hava, saatlik"> | <img src="assets/screens/weather2.png" alt="Hava, 7 gün"> |
| **Odak** | **Raf** |
| <img src="assets/screens/timer.png" alt="Odak"> | <img src="assets/screens/tray.png" alt="Raf"> |
| **Sistem** | **Cihazlar** |
| <img src="assets/screens/system.png" alt="Sistem"> | <img src="assets/screens/devices.png" alt="Cihazlar"> |
| **Yapılacak** | **Genel** |
| <img src="assets/screens/todo.png" alt="Yapılacak"> | <img src="assets/screens/home.png" alt="Genel"> |

### Ayarlar

Ayarlar adanın sağ üstündeki **•••** ile, bildirim alanındaki Tepe simgesiyle ya da Tepe'yi ikinci kez çalıştırarak açılır. Ayarlar açıkken ada da açık kalır, her değişiklik anında görünür.

| Görünüm | Düzen |
|:-:|:-:|
| <img src="assets/screens/settings-appearance.png" alt="Ayarlar: Görünüm"> | <img src="assets/screens/settings-layout.png" alt="Ayarlar: Düzen"> |
| **Takvim** | **Futbol** |
| <img src="assets/screens/settings-calendar.png" alt="Ayarlar: Takvim"> | <img src="assets/screens/settings-football.png" alt="Ayarlar: Futbol"> |
| **Claude Code** | **Genel** |
| <img src="assets/screens/settings-claude.png" alt="Ayarlar: Claude Code"> | <img src="assets/screens/settings-general.png" alt="Ayarlar: Genel"> |

| Sayfa | Neler var |
|---|---|
| **Görünüm** | Nerede ve hangi ekranda görüneceği, ada boyutu, dil (Türkçe / English), cam ya da klasik arayüz, vurgu rengi |
| **İçerik** | Albüm kapağı, pil şeritleri, şarkı sözleri, düşük pil bildirimi, pano geçmişi boyutu |
| **Takvim** | Google/iCloud takvimlerini iCal adresiyle ekleme, Türkiye resmî tatilleri |
| **Claude Code** | Claude Code'a bağlanma, Claude bildirimleri |
| **Cihazlar** | Pili gösterilecek kablosuz cihazlar |
| **Futbol** | Favori takımlar, takip edilen ligler, gol efektini deneme |
| **Düzen** | Sekmeleri gizleme ve sıralama, Genel kartlarının sırası ve boyutu |
| **Genel** | Windows ile başlat, güncellemeler, oyunlarda gizlen, çıkış |

## Claude Code

Tepe, [Claude Code](https://claude.com/claude-code) ile yan yana çalışmak için tasarlandı. Ayarlar › Claude Code › **Claude Code'a bağla** ile:

- **Ne yaptığını görürsün.** Claude çalışırken adanın kenarı renklenir. Claude sekmesinde hangi projede ne yaptığı (okuyor, düzenliyor, komut çalıştırıyor, test ediyor) ve değişen satırlar görünür.
- **İzni adadan verirsin.** Claude izin istediğinde ada kendiliğinden açılır: hangi proje, hangi araç, ne yapılacak. Altında **İzin ver** ve **Reddet** durur. 30 saniye içinde cevap vermezsen Tepe çekilir ve Claude kendi penceresiyle sorar. Hiçbir şey kendiliğinden onaylanmaz.
- **Bitince haber alırsın.** İş bitince bildirim gelir, Genel'deki "bugünkü iş" sayacı artar.
- **Limitlerini görürsün.** 5 saatlik ve haftalık kullanım yüzdesi, ne zaman yenileneceği ve son 7 günün grafiği. Claude Code'a terminalden giriş yaptıysan (`claude`, ardından `/login`) değerler doğrudan Anthropic'ten gelir. Giriş yoksa yerel kayıtlardan tahmin edilir ve **TAHMİNİ** diye işaretlenir.

<details>
<summary><b>Nasıl çalışır, güvenli mi?</b></summary>

<br>

- Tepe, `~/.claude/settings.json` dosyasına kendi hook'larını ekler. Önce yedek alır, diğer ayarlarına dokunmaz. Bağlantıyı aynı sayfadan kaldırabilirsin.
- Durum bildiren hook'lar **async** çalışır, Claude'u hiç bekletmez. Yalnızca izin hook'u adadan gelecek cevabı en fazla 30 saniye bekler.
- İzin isteği bilgisayarın içindeki yerel bir boruyla (named pipe) iletilir. Boru ağdan gelen bağlantıları reddeder, hook da yalnızca kurulu Tepe'nin kendisiyle konuşur. Başka bir program araya girip senin yerine onay veremez.
- Limit sorgusunda Claude Code'un giriş anahtarı yalnızca `api.anthropic.com`'a gider. Kaydedilmez, başka bir yere gönderilmez.
- `target` klasöründen çalışan geliştirme derlemeleri Claude hook'larına dokunmaz.

</details>

## Kurulum

> **Gereken:** Windows 11, 64 bit. Windows 10'da da çalışır, ama Segoe Fluent simgeleri olmadığı için bazı simgeler boş görünür.

1. [Releases](https://github.com/onurkarakoyun/tepe/releases/latest) sayfasından son **`tepe.exe`**'yi indir ve çift tıkla.
2. SmartScreen *"Windows bilgisayarınızı korudu"* derse **Ek bilgi › Yine de çalıştır**'a bas. Exe imzalı olmadığı için bu uyarı çıkar.
3. Tepe kendini `%LOCALAPPDATA%\Programs\Tepe\` klasörüne kurar, Masaüstü'ne ve Başlat menüsüne kısayol ekler. İndirdiğin dosyayı silebilirsin.
4. Ekranın üst ortasında küçük bir çentik belirir. Fareyi üzerine götür.
5. İstersen Ayarlar › Genel › **Windows ile başlat**'ı aç. Tepe oturum açılınca çalışan bir görev kurar, yönetici izni gerekmez.

### İlk ayarlar

Hepsi isteğe bağlı; Tepe bunlar olmadan da çalışır.

| | Nasıl |
|---|---|
| **Takvim** | Google Takvim › Ayarlar › takvimi seç › *iCal biçimindeki gizli adres*'i kopyala. Tepe › Ayarlar › Takvim › *Takvim ekle*. |
| **Futbol** | Ayarlar › Futbol: ligleri seç, favori takımlarını ekle. Anahtar gerekmez. |
| **Claude Code** | Ayarlar › Claude Code › *Claude Code'a bağla*. Gerçek limitler için terminalde bir kez `claude` → `/login`. |

### Güncelleme ve kaldırma

- **Güncelleme:** Tepe açılıştan bir dakika sonra ve günde iki kez yeni sürüme bakar. Yeni sürüm çıkınca bildirim gönderir, adanın üst çubuğunda yeşil bir **Güncelle** düğmesi belirir (bildirim alanındaki Tepe simgesinin menüsünde de). Basınca yeni exe indirilir ve Tepe yeniden açılır. Ayarlar, takvimler, notlar ve yapılacaklar korunur.
- **Kaldırma:** Ayarlar › Genel'de *Windows ile başlat*'ı kapat, Claude Code bağlantısını kaldır, *Çıkış*'a bas. Ardından `%LOCALAPPDATA%\Programs\Tepe` klasörünü ve kısayolları sil. Ayarları da silmek için: `HKCU\Software\Tepe` ve `%APPDATA%\Tepe`.

## Sorun giderme

<details>
<summary><b>Ada görünmüyor</b></summary>

Tam ekran bir oyun ya da video açıksa Tepe gizlenir (Ayarlar › Genel › *Oyunlarda gizlen*). Bildirim alanındaki Tepe simgesinden ayarları açabilirsin.
</details>

<details>
<summary><b>Cihazımın pili görünmüyor</b></summary>

Bir terminalde `& "$env:LOCALAPPDATA\Programs\Tepe\tepe.exe" pil | Out-Host` çalıştır; Tepe'nin bulduğu cihazları ve pil seviyelerini yazar. Cihazın listede yoksa, modeliyle birlikte bir issue açman yeter.
</details>

<details>
<summary><b>Claude limitleri "TAHMİNİ" yazıyor</b></summary>

Claude Code'a terminalden giriş yapılmamış. Bir terminalde `claude` yazıp `/login` ile giriş yap; birkaç dakika içinde gerçek değerler gelir.
</details>

<details>
<summary><b>Ayarlar ya da yapılacaklar kaybolmuş gibi</b></summary>

Tepe paketli (Microsoft Store/MSIX) bir uygulamanın içinden başlatılırsa Windows onu o uygulamanın özel bir kopyasına yazdırır. Tepe bunu fark edip kendini normal yoldan yeniden açar ve o kopyada kalanları açılışta asıl dosyalarla birleştirir.
</details>

<details>
<summary><b>Tepe çöktü</b></summary>

Windows onu yeniden başlatır. Nerede çöktüğü `%LOCALAPPDATA%\Tepe\cokme.txt`'ye yazılır. Bu dosyayla bir [issue](https://github.com/onurkarakoyun/tepe/issues) açabilirsin.
</details>

## Geliştirme

**Gerekenler:** [Rust](https://rustup.rs) (stable, `x86_64-pc-windows-msvc`) ve Visual Studio Build Tools'tan *C++ ile masaüstü geliştirme* (MSVC bağlayıcısı ve Windows SDK; `rc.exe` simgeyi exe'ye gömer).

```powershell
git clone https://github.com/onurkarakoyun/tepe
cd tepe
cargo build --release
.\target\release\tepe.exe
```

`target` klasöründen çalışan derlemeler kendini kurmaz, açılış görevine ve Claude hook'larına dokunmaz; kurulu sürümü bozmadan denenebilir. Aynı anda yalnızca bir Tepe çalışır, önce kurulu olanı kapat. Testler için `cargo test`.

**Sürüm yayınlamak:** `Cargo.toml`'daki sürümü artır, `git tag v0.x.y`, `git push origin main v0.x.y`. GitHub Actions exe'yi derleyip Releases'a ekler.

<details>
<summary><b>Kod haritası</b></summary>

| Dosya | Görevi |
|---|---|
| `main.rs` | Giriş noktası. `tepe.exe hook` ve `tepe.exe permit` Claude Code için çalışır |
| `overlay.rs` | Ada ve şerit pencereleri, sekmeler, çizim, fare, kısayollar |
| `neo.rs` | Sekme sayfaları (Genel, Müzik, Claude, Ajanda, Raf, Modlar, izin kartı…) |
| `motion.rs` | Yaylar, kayan seçim merceği, anahtar ve buton hareketleri |
| `canvas.rs` | Katmanlı pencereler için 2B çizici: yuvarlak kutu, gölge, cam kırılması, mercek, yazı |
| `glass.rs` | Adanın arkasındaki ekranı alıp buzlu cama çevirir |
| `settings_win.rs` | Ayarlar penceresi |
| `state.rs` | Paylaşılan durum, HKCU ayarları |
| `media.rs` · `lyrics.rs` · `audio.rs` | Çalan şarkı, lrclib.net sözleri, ses seviyeleri |
| `extras.rs` | Sayaç, pano, notlar, takvim (iCal), hava durumu |
| `todo.rs` · `shelf.rs` · `modes.rs` · `notifs.rs` | Yapılacaklar, Raf, Modlar, bildirim geçmişi |
| `football.rs` | Skorlar, maç ve takım sayfaları, gol efekti |
| `claude.rs` · `permit.rs` · `usage.rs` | Claude Code hook'ları, adadan izin, limitler |
| `taskbar.rs` · `battery.rs` · `bat/` · `hid.rs` | Görev çubuğu şeridi, kablosuz cihaz pilleri (marka başına bir dosya) |
| `sysmon.rs` · `tools.rs` · `games.rs` | Sistem ölçümleri, kısayol araçları, oyun kütüphanesi |
| `http.rs` · `i18n.rs` · `input.rs` | WinHTTP istemcisi, arayüz dili, yazı kutusu |
| `install.rs` · `update.rs` · `crash.rs` | Kurulum, güncelleme, çökme kaydı |

</details>

<details>
<summary><b>Hata ayıklama değişkenleri</b></summary>

| Değişken | Etkisi |
|---|---|
| `TEPE_PREVIEW=<sekme>` | Ada o sekmede açık başlar: `home`, `music`, `claude`, `timer`, `calendar`, `todo`, `tray`, `modes`, `football`, `match`, `weather`, `weather2`, `system`, `devices`, `notifs`… |
| `TEPE_GOAL=1` | 3 sn sonra gol efektini oynatır (`TEPE_GOAL=<ev id>,<dep id>` logolarla) |
| `TEPE_SETTINGS_PAGE=0..9` | Ayarlar o sayfada açılır |
| `TEPE_GESTURE=0..10` | Nova'nın animasyonlarından birini tekrarlar |
| `TEPE_HOOK_LOG=<dosya>` | Hook verisini ve izin hook'unun neden cevap vermediğini yazar |
| `TEPE_NO_INSTALL=1` | Exe kendini kurmaz |
| `TEPE_PERF=<dosya>` | 5 saniyede bir kaç kare çizildiğini, cam kopyalarını ve sürelerini dosyaya yazar (takılma için) |
| `TEPE_FAKE_UPDATE=v9.9.9` | Gerçek sürüm olmadan Güncelle düğmesini gösterir |
| `TEPE_OFFLINE_SECS=<n>` | İlk n saniye internet yokmuş gibi davranır (bağlantı gelince yenilemeyi denemek için) |

</details>

<details>
<summary><b>Pil protokolleri</b></summary>

Tepe cihazlara yalnızca belgelenmiş "pil kaç?" sorularını gönderir; ayar, ışık ya da yazılım değiştiren hiçbir komut yollamaz.

| Marka | Cihazlar | Kaynak |
|:--|:--|:--|
| **Razer** | ~50 kablosuz fare ve klavye (DeathAdder, Viper, Basilisk, Naga, Cobra, BlackWidow, DeathStalker…) | OpenRazer |
| **Logitech** | Unifying, Lightspeed, Bolt alıcılı fare ve klavyeler (HID++ 1.0/2.0); G533/G535/G733/G935/PRO X kulaklıklar | Solaar, HeadsetControl |
| **SteelSeries** | Apex Pro Mini; Arctis / Arctis Nova kulaklıklar; Aerox, Prime, Rival kablosuz fareler | HeadsetControl, rivalcfg |
| **HyperX** | Cloud III, Cloud II, Cloud Alpha / Alpha 2, Cloud Flight, Cloud III S Wireless | HeadsetControl |
| **Corsair** | Void ailesi, Virtuoso XT / SE / Max, HS80 Max | HeadsetControl |
| **Kumandalar** | Xbox (XInput), DualShock 4, DualSense / Edge | Linux hid-sony, hid-playstation |
| **Bluetooth** | Pil bildiren her cihaz (kulaklık, fare, klavye, kumanda) | Windows aygıt özelliği `{104EA319-…},2` |

</details>

<br>

<div align="center">
<sub>Rust ve saf Win32 ile yapıldı.</sub>
</div>

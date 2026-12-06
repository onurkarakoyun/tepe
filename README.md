# Tepe

Windows için ekranın tepesinde duran küçük bir kişisel asistan: **Nova**. Rust ve saf Win32 ile yazıldı, az bellek kullanır.

- **Ada:** ekranın üst kenarına yapışık çentik. İçinde Nova'nın iki parlayan gözü var; müzikte sallanır, Claude çalışırken etrafa bakınır, izin beklerken irileşir, iş bitince güler, dinlerken gözleri sesle büyür, uzun süre bir şey olmazsa uyur.
  - Üzerine gelince açılır: üstte tarih ve saat, solda Nova ve sekmeye göre büyük bir değer, altta simgeli sekme çubuğu (mikrofon, sekmeler, ayarlar dişlisi).
  - Sekmeler: **Genel**, **Müzik** (kapak, kontroller, zamanlı şarkı sözleri), **Claude** (istek, son adımlar, OKU / DÜZENLE / TEST / BİTTİ), **Nova** (Gemini sohbeti), **Sayaç** (5/15/25/50 dk odak zamanlayıcı), **Takvim** (telefondaki takvim, gizli iCal adresiyle), **Pano** (kopyalananlar; yalnız bellekte, şifre yöneticilerininki alınmaz), **Notlar**, **Sistem** (CPU, GPU, VRAM, RAM, C: diski, ağ), **Cihazlar**.
  - Küçükken tıklamalar arkasına geçer (tarayıcı sekmesi açmak gibi); fare üzerinde kısa bir an durunca açılır.
- **Görev çubuğu şeridi:** çalan şarkı ve pil seviyeleri. "İkisi birden" modunda şarkı adı adada tekrar yazılmaz.
- **Nova (Gemini):** kendi ücretsiz API anahtarınla.
  - `Ctrl+Alt+G` yazarak sorar, `Ctrl+Alt+Space` ya da mikrofon düğmesi sesle sorar.
  - İstenirse "Nova" diye seslenince dinlemeye başlar (Ayarlar › Asistan; varsayılan kapalı). Uyandırma sözcüğü cihazdaki Windows konuşma tanıyıcısıyla tanınır; soru, kayıt olarak Gemini'ye gider, cevap Türkçe sesle okunur.
  - Anahtar HKCU'da DPAPI ile şifreli saklanır. Model meşgulse sıradaki modele geçer.
- **Oyun modu:** tam ekran oyun ya da video açıkken (Valorant, CS2, Fortnite ve diğerleri) iki pencere de gizlenir, zamanlayıcılar, pil okuma, sistem ölçümü ve uyandırma sözcüğü durur.
- **Kablosuz cihaz pilleri:** Razer DeathAdder V3 Pro, SteelSeries Apex Pro Mini Wireless, HyperX Cloud III Wireless (USB alıcı üzerinden) ve bağlı tüm Bluetooth cihazları (Xbox kolu, kulaklıklar, BLE mouse; Windows'un okuduğu pil değeri).
- **Şarkı sözleri:** lrclib.net'ten (anahtarsız); yalnız şarkı adı, sanatçı ve süre gönderilir.
- **Claude Code durumu:** hook'lar üzerinden hangi oturumun çalıştığını, izin beklediğini ya da bitirdiğini gösterir.
- Yatay ayarlar penceresi (kenar çubuğunda sayfalar), tepsi simgesi, düşük pil bildirimi, Windows ile başlatma.

Sistem sayaçları yalnızca Sistem sekmesi açıkken ölçülür. Windows kilit ekranı ayrı, korumalı bir masaüstünde çalışır; normal uygulamalar orada pencere gösteremez.

Eski adı Seritbar'dı; ilk açılışta ayarlar, Gemini anahtarı ve otomatik başlatma kaydı yeni ada taşınır, Claude Code hook'ları yeni exe yoluna güncellenir.

## Derleme

```powershell
cargo build --release
```

Proje klasörünün yolu çok uzunsa (260 karakter sınırı) bağlayıcı hata verebilir; o durumda `CARGO_TARGET_DIR` ile kısa bir klasör seçin.

## Claude Code bağlantısı

Ayarlar › Claude Code › **Claude Code'a bağla**, `~/.claude/settings.json` dosyasına şu olaylar için `tepe.exe hook` komutunu **async** hook olarak ekler: SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Notification, Stop, SessionEnd. İlk değişiklikten önce dosyanın yedeği alınır. Hook'lar Claude Code'a hiçbir şey geri yazmaz, yani onu bekletmez ve kararlarını etkilemez. Aynı düğme hook'ları geri kaldırır. Exe taşınırsa Tepe açılışta hook yolunu kendisi günceller.

## Hata ayıklama

- `TEPE_PREVIEW=home|music|claude|gemini|timer|calendar|clipboard|notes|system|devices`: ada açık halde başlar (ekran görüntüsü için).
- `TEPE_ASK="soru"`: açılışta Nova'ya yazılı bir soru gönderir.
- `TEPE_SETTINGS_PAGE=0..5`: ayarlar penceresi o sayfada açılır.
- `TEPE_HOOK_LOG=<dosya>`: hook sürecinin aldığı ve gönderdiği veriyi dosyaya yazar.

## Pil protokolleri

- Razer: OpenRazer'ın 90 baytlık feature report'u (sınıf 0x07, komut 0x80/0x84).
- SteelSeries Apex Pro Mini: 0xFFC1 koleksiyonunun "güncel" input report'u (`00 12 VV`), komut gönderilmez — BatteryHub projesinden.
- HyperX Cloud III Wireless: 0xFF13 koleksiyonuna `66 89` output report'u, yanıtın 4. baytı.

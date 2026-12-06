# Seritbar

Windows için küçük, az bellek kullanan bir görev çubuğu / ada aracı (Rust, saf Win32).

- **Çalan şarkı:** Spotify, tarayıcılar ve Windows medya oturumu kullanan her uygulama. Çerçeveli kapak resmi; uzun isimler kısaltılır, fare üzerine gelince kayar.
- **Kablosuz cihaz pilleri:** Razer DeathAdder V3 Pro, SteelSeries Apex Pro Mini Wireless, HyperX Cloud III Wireless (USB alıcı üzerinden).
- **Üç görünüm:** görev çubuğunda şerit (müzik ve pil), ekranın üst kenarına yapışık çentik şeklinde ada (her şey) ya da ikisi birden.
- **Ada:** iki parlayan gözlü küçük bir yüz; müzikte sallanır, Claude çalışırken etrafa bakınır, izin beklerken irileşir, iş bitince güler, uzun süre bir şey olmazsa uyur. Üzerine gelince büyür; sekmeler: Genel (saat, tarih, özet), Müzik (kapak, ilerleme, zamanlı şarkı sözleri), Claude, Gemini, Cihazlar.
- **Gemini:** kendi ücretsiz API anahtarınızla adadan soru sorun; `Ctrl+Alt+G` her yerden açar. Anahtar HKCU'da DPAPI ile şifreli saklanır.
- **Şarkı sözleri:** lrclib.net'ten (anahtarsız); yalnız şarkı adı, sanatçı ve süre gönderilir. Ayarlardan kapatılabilir.
- **Claude Code durumu:** Claude Code hook'ları üzerinden hangi oturumun çalıştığını, izin beklediğini ya da bitirdiğini gösterir, isterse bildirim verir.
- Tepsi simgesi, ayarlar penceresi, düşük pil bildirimi, Windows ile başlatma.

Programın kendi belleği yaklaşık 4–5 MB, exe yaklaşık 480 KB.

Windows kilit ekranı ayrı, korumalı bir masaüstünde çalışır; normal uygulamalar orada pencere gösteremez. Kilit ekranında çalan şarkıyı Windows kendisi gösterir.

## Derleme

```powershell
cargo build --release
```

Proje klasörünün yolu çok uzunsa (260 karakter sınırı) bağlayıcı hata verebilir; o durumda `CARGO_TARGET_DIR` ile kısa bir klasör seçin.

## Claude Code bağlantısı

Ayarlar › **Claude Code'a bağla**, `~/.claude/settings.json` dosyasına şu olaylar için `seritbar.exe hook` komutunu **async** hook olarak ekler: SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Notification, Stop, SessionEnd. İlk değişiklikten önce dosyanın yedeği `settings.json.seritbar-yedek` olarak alınır. Hook'lar Claude Code'a hiçbir şey geri yazmaz, yani onu bekletmez ve kararlarını etkilemez. Aynı düğme hook'ları geri kaldırır.

Exe'yi başka bir klasöre taşırsanız bağlantıyı kapatıp yeniden açın (hook'lar exe'nin tam yolunu kullanır).

## Hata ayıklama

- `SERITBAR_PREVIEW=home|music|claude|gemini|devices`: ada açık halde başlar (ekran görüntüsü için).
- `SERITBAR_HOOK_LOG=<dosya>`: hook sürecinin aldığı ve gönderdiği veriyi dosyaya yazar.

## Pil protokolleri

- Razer: OpenRazer'ın 90 baytlık feature report'u (sınıf 0x07, komut 0x80/0x84).
- SteelSeries Apex Pro Mini: 0xFFC1 koleksiyonunun "güncel" input report'u (`00 12 VV`), komut gönderilmez — BatteryHub projesinden.
- HyperX Cloud III Wireless: 0xFF13 koleksiyonuna `66 89` output report'u, yanıtın 4. baytı.

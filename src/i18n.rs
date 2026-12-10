//! The interface language. The app is written in Turkish; with English
//! picked, every text on its way to the screen goes through `t()`, which looks
//! it up whole, then piece by piece (split on " · ", " › "…), then against
//! templates with `{}` holes ("{} dk" → "{} min").

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

/// 0: Türkçe, 1: English
static LANG: AtomicU32 = AtomicU32::new(0);

pub fn set(lang: u32) {
    if LANG.swap(lang.min(1), Ordering::Relaxed) != lang.min(1) {
        *CACHE.lock().unwrap() = None;
    }
}

pub fn en() -> bool {
    LANG.load(Ordering::Relaxed) == 1
}

const MONTHS: [[&str; 12]; 2] = [
    ["Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara"],
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
];
const MONTHS_FULL: [[&str; 12]; 2] = [
    ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"],
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
];
/// Sunday first, like GetLocalTime's wDayOfWeek
const DAYS: [[&str; 7]; 2] = [["Paz", "Pzt", "Sal", "Çar", "Per", "Cum", "Cmt"], ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]];
const DAYS_FULL: [[&str; 7]; 2] = [
    ["Pazar", "Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi"],
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"],
];

fn li() -> usize {
    en() as usize
}
/// Short month name, 0 = January.
pub fn month(i: usize) -> &'static str {
    MONTHS[li()][i % 12]
}
pub fn month_full(i: usize) -> &'static str {
    MONTHS_FULL[li()][i % 12]
}
/// Short day name, 0 = Sunday.
pub fn day(i: usize) -> &'static str {
    DAYS[li()][i % 7]
}
pub fn day_full(i: usize) -> &'static str {
    DAYS_FULL[li()][i % 7]
}

/// Marks a text as the user's own content (song, event, note, file name...):
/// `t()` strips the mark and hands the rest back untouched, so it is drawn and
/// measured verbatim. Build mixed labels as `raw(&format!("{} - {x}", t(fixed)))`.
const RAW: char = '\u{E000}';

pub fn raw(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mut o = String::with_capacity(s.len() + 3);
    o.push(RAW);
    o.push_str(s);
    o
}

/// Uppercase for small-caps labels: the Turkish way (i → İ) in Turkish.
/// A `raw` text stays raw (and is not translated).
pub fn upper(s: &str) -> String {
    if let Some(rest) = s.strip_prefix(RAW) {
        return raw(&upper_chars(rest));
    }
    upper_chars(&t(s))
}

fn upper_chars(s: &str) -> String {
    if en() {
        return s.to_uppercase();
    }
    s.chars()
        .map(|c| match c {
            'i' => "İ".to_string(),
            'ı' => "I".to_string(),
            c => c.to_uppercase().to_string(),
        })
        .collect()
}

static CACHE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// The text in the chosen language.
pub fn t(s: &str) -> Cow<'_, str> {
    if let Some(rest) = s.strip_prefix(RAW) {
        return Cow::Borrowed(rest);
    }
    if !en() || s.is_empty() || s.len() > 300 {
        return Cow::Borrowed(s);
    }
    {
        let c = CACHE.lock().unwrap();
        if let Some(v) = c.as_ref().and_then(|m| m.get(s)) {
            return if v == s { Cow::Borrowed(s) } else { Cow::Owned(v.clone()) };
        }
    }
    let out = tr(s);
    let mut c = CACHE.lock().unwrap();
    let m = c.get_or_insert_with(HashMap::new);
    // song titles, chat lines…: don't let them pile up
    if m.len() > 3000 {
        m.clear();
    }
    m.insert(s.to_string(), out.clone());
    if out == s {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(out)
    }
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| EXACT.iter().copied().collect())
}

/// Turkish lowercase (İ → i, I → ı).
fn tr_lower(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'İ' => "i".to_string(),
            'I' => "ı".to_string(),
            c => c.to_lowercase().to_string(),
        })
        .collect()
}

/// The table again, keyed by lowercase Turkish.
fn lowtable() -> &'static HashMap<String, &'static str> {
    static T: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    T.get_or_init(|| EXACT.iter().map(|(k, v)| (tr_lower(k), *v)).collect())
}

const SEPS: [&str; 7] = ["  ·  ", " · ", "  /  ", " / ", " › ", "\t", "\n"];

fn tr(s: &str) -> String {
    if let Some(v) = table().get(s) {
        return v.to_string();
    }
    // a label drawn in capitals (ÇALIYOR, 5 SAATLİK SINIR): find the sentence-case entry
    if s.chars().any(|c| c.is_alphabetic()) && !s.chars().any(|c| c.is_lowercase()) {
        if let Some(v) = lowtable().get(&tr_lower(s)) {
            return v.to_uppercase();
        }
    }
    // keep leading/trailing spaces and decorations as they are
    let core = s.trim();
    if core.len() != s.len() && !core.is_empty() {
        let (a, b) = (s.find(core).unwrap_or(0), s.len() - s.trim_end().len());
        return format!("{}{}{}", &s[..a], tr(core), &s[s.len() - b..]);
    }
    for sep in SEPS {
        if s.contains(sep) {
            return s.split(sep).map(tr).collect::<Vec<_>>().join(sep);
        }
    }
    for (from, to) in TEMPLATES {
        if let Some(holes) = matches(s, from) {
            let mut out = String::new();
            let mut it = holes.into_iter();
            for (k, part) in to.split("{}").enumerate() {
                if k > 0 {
                    out.push_str(&it.next().map(|h| tr(h)).unwrap_or_default());
                }
                out.push_str(part);
            }
            return out;
        }
    }
    s.to_string()
}

/// The pieces of `s` filling the `{}` holes of `pat`, if it fits.
fn matches<'a>(s: &'a str, pat: &str) -> Option<Vec<&'a str>> {
    let lits: Vec<&str> = pat.split("{}").collect();
    if lits.len() < 2 {
        return None;
    }
    let mut rest = s.strip_prefix(lits[0])?;
    let mut holes = Vec::new();
    for (k, lit) in lits.iter().enumerate().skip(1) {
        let last = k == lits.len() - 1;
        let at = if last {
            if !rest.ends_with(lit) {
                return None;
            }
            rest.len() - lit.len()
        } else {
            rest.find(lit).filter(|_| !lit.is_empty())?
        };
        let h = &rest[..at];
        if h.is_empty() {
            return None;
        }
        holes.push(h);
        rest = &rest[at + lit.len()..];
    }
    Some(holes)
}

/// Most specific first: the first one that fits is used.
const TEMPLATES: &[(&str, &str)] = &[
    ("{} kaldı", "{} left"),
    ("{} gecikmiş", "{} overdue"),
    ("Bitiş {}", "Ends {}"),
    ("{} dk sonra", "in {} min"),
    ("{} sa {} dk sonra", "in {} h {} min"),
    ("{} gün sonra", "in {} days"),
    ("5 sa: {} token", "5 h: {} tokens"),
    ("7 günde {} token", "{} tokens in 7 days"),
    ("Tepe {} çıktı", "Tepe {} is out"),
    ("{} indiriliyor, birazdan yeniden açılır…", "Downloading {}, it will restart shortly…"),
    ("{} hazır", "{} ready"),
    ("GitHub {} döndü", "GitHub returned {}"),
    ("Sürüm {}", "Version {}"),
    ("Takvim alınamadı ({})", "Couldn't fetch the calendar ({})"),
    ("ESPN hatası ({})", "ESPN error ({})"),
    ("Gemini hatası ({})", "Gemini error ({})"),
    ("Takvim {}", "Calendar {}"),
    ("Canlı {}", "Live {}"),
    ("Favoriler {}", "Favourites {}"),
    ("Tümü {}", "All {}"),
    ("+{} oturum", "+{} sessions"),
    ("{} yeni bildirim", "{} new notifications"),
    ("{} CANLI MAÇ", "{} LIVE MATCHES"),
    ("{} oyun", "{} games"),
    ("{} öğe", "{} items"),
    ("{} maç", "{} matches"),
    ("{} gün sonra", "in {} days"),
    ("{} gün", "{} days"),
    ("{} sa {} dk", "{} h {} min"),
    ("{} dk", "{} min"),
    ("{} sa", "{} h"),
    ("{} saat", "{} hours"),
    ("{}'de yenilenir", "resets at {}"),
    ("{}'da yenilenir", "resets at {}"),
    ("{} yenilenir", "resets {}"),
    ("{} token", "{} tokens"),
    ("{} mesaj", "{} messages"),
    ("Bugün {} istek", "Today {} requests"),
    ("{} GB boş", "{} GB free"),
    ("{} meşgul", "{} busy"),
    ("{} kaçırdı", "{} missed"),
    ("{} (k.k.)", "{} (o.g.)"),
    ("Kırmızı kart {}", "Red card {}"),
    ("Penaltı kaçtı {}", "Missed penalty {}"),
    ("⚽ GOL! {} (örnek)", "⚽ GOAL! {} (sample)"),
    ("⚽ GOL! {}", "⚽ GOAL! {}"),
    ("Resim {}", "Image {}"),
    ("Panodaki metin: {}", "Text on the clipboard: {}"),
    ("Sen: {}", "You: {}"),
    ("{} panoya kopyalandı", "{} copied to the clipboard"),
    ("En yüksek {}", "High {}"),
    ("En düşük {}", "Low {}"),
    ("CPU %{}", "CPU {}%"),
    ("RAM %{}", "RAM {}%"),
    ("GPU %{}", "GPU {}%"),
    ("5 sa %{}", "5 h {}%"),
    ("5 sa {}", "5 h {}"),
    ("{}  ⚡ şarjda", "{}  ⚡ charging"),
    ("%{}", "{}%"),
    ("Düşünüyor{}", "Thinking{}"),
    ("Kayıt {}", "Recording {}"),
    ("Belgeler › Tepe Ses Kayıtları › {}", "Documents › Tepe Recordings › {}"),
    ("{}, saat {}", "{}, at {}"),
    ("{}° {}", "{}° {}"),
    ("{} modu", "{} mode"),
    ("{} dosya rafa kondu", "{} files added to shelf"),
    ("{} dosya rafa geldi", "{} files arrived on shelf"),
    ("{} dosya taşındı", "{} files moved"),
    ("{} dosya kopyalandı", "{} files copied"),
    ("{} seçili", "{} selected"),
    ("{} dosya", "{} files"),
    ("{}° {}", "{}° {}"),
];

const EXACT: &[(&str, &str)] = &[
    // ---- the new look
    ("Çalmıyor", "Not playing"),
    ("Durdur", "Stop"),
    ("Ay", "Month"),
    ("Bitti", "Done"),
    ("Yeni", "New"),
    ("Klasik", "Classic"),
    ("Arayüz", "Interface"),
    ("Yeni: siyah ada · Cam: arkası bulanık cam · Klasik: Nova ve cam kartlar", "New: black island · Glass: frosted, see-through · Classic: Nova and glass cards"),
    ("Cam", "Glass"),
    ("Sıradaki", "Up next"),
    ("Çalışıyor", "Working"),
    ("oturum", "sessions"),
    ("Odaktasın", "Focusing"),
    ("+5 dk", "+5 min"),
    ("Başlamaya hazır", "Ready to start"),
    ("5 saatlik limit", "5-hour limit"),
    ("Süreyi cetvelden seç", "Pick a length on the ruler"),
    ("Yaklaşan etkinlik yok", "Nothing coming up"),
    ("Spotify ya da tarayıcıda bir şey aç; burada görünür.", "Play something in Spotify or a browser; it shows up here."),
    // ---- tabs, cards, tools
    ("Genel", "Home"),
    // the settings page (marked with a zero-width space), not the island tab
    ("Genel\u{200B}", "General"),
    ("Müzik", "Music"),
    ("Takvim", "Calendar"),
    ("Hava", "Weather"),
    ("Futbol", "Football"),
    ("Sistem", "System"),
    ("Piller", "Batteries"),
    ("Sayaç", "Timer"),
    ("Bildirimler", "Notifications"),
    ("Bildirim", "Notification"),
    ("Yapılacaklar", "To-do"),
    ("Yapılacak", "To-do"),
    ("Notlar", "Notes"),
    ("Pano", "Clipboard"),
    ("Araçlar", "Tools"),
    ("ARAÇLAR", "TOOLS"),
    ("Oyunlar", "Games"),
    ("Cihazlar", "Devices"),
    ("Odak", "Focus"),
    ("Uyanık tut", "Keep awake"),
    ("Ekran al", "Screenshot"),
    ("Renk seç", "Pick colour"),
    ("Hesapla", "Calculate"),
    ("Kronometre", "Stopwatch"),
    ("Ses kaydı", "Voice memo"),
    ("Adayı sabitle", "Pin island"),
    ("Panoyu sil", "Clear clipboard"),
    ("Ekran kaydı", "Screen record"),
    ("Çevir", "Translate"),
    ("AI işlemleri", "AI actions"),
    ("Ses karıştırıcı", "Volume mixer"),
    ("AI kullanımı", "AI usage"),
    ("AI sohbet", "AI chat"),
    ("Odak zamanlayıcı", "Focus timer"),
    ("Oyun kütüphanesi", "Game library"),
    ("Uygulama sesleri", "App volumes"),
    ("Uygulamaların sesi", "App volumes"),
    // ---- greetings, time words
    ("Günaydın", "Good morning"),
    ("İyi günler", "Good afternoon"),
    ("İyi akşamlar", "Good evening"),
    ("İyi geceler", "Good night"),
    ("Bugün", "Today"),
    ("bugün", "today"),
    ("Yarın", "Tomorrow"),
    ("yarın", "tomorrow"),
    ("Dün", "Yesterday"),
    ("Şimdi", "Now"),
    ("şimdi", "now"),
    ("Tüm gün", "All day"),
    ("Saatlik", "Hourly"),
    ("7 gün", "7 days"),
    ("Gün", "Day"),
    ("Hafta", "Week"),
    ("5 saat", "5 hours"),
    ("5 sa", "5 h"),
    ("5 dk", "5 min"),
    ("15 dk", "15 min"),
    ("25 dk", "25 min"),
    ("50 dk", "50 min"),
    ("Pt", "Mo"),
    ("Sa", "Tu"),
    ("Ça", "We"),
    ("Pe", "Th"),
    ("Cu", "Fr"),
    ("Ct", "Sa"),
    ("Pz", "Su"),
    ("Pa", "Su"),
    // ---- weather
    ("Açık", "Clear"),
    ("Parçalı bulutlu", "Partly cloudy"),
    ("Kapalı", "Off"),
    ("Sisli", "Foggy"),
    ("Çisenti", "Drizzle"),
    ("Yağmurlu", "Rainy"),
    ("Karlı", "Snowy"),
    ("Sağanak", "Showers"),
    ("Kar sağanağı", "Snow showers"),
    ("Fırtına", "Thunderstorm"),
    ("Hissedilen", "Feels like"),
    ("Nem", "Humidity"),
    ("Rüzgar", "Wind"),
    ("Hava durumu alınıyor…", "Getting the weather…"),
    ("Open-Meteo · birkaç saniye sürebilir", "Open-Meteo · may take a few seconds"),
    // ---- header / status words
    ("BAĞLI DEĞİL", "NOT CONNECTED"),
    ("BOŞ", "EMPTY"),
    ("CANLI", "LIVE"),
    ("DURAKLADI", "PAUSED"),
    ("HAVA", "WEATHER"),
    ("HAZIR", "READY"),
    ("KAYIT", "RECORDING"),
    ("KOPYA", "COPIES"),
    ("KRONOMETRE", "STOPWATCH"),
    ("NOT", "NOTES"),
    ("ODAK", "FOCUS"),
    ("OKU", "READ"),
    ("OKUYOR", "READING"),
    ("UYANIK", "AWAKE"),
    ("YAPILACAK", "TO-DO"),
    ("İSTEK", "REQUESTS"),
    ("BOŞTA", "IDLE"),
    ("BİLDİRİM", "NOTIFICATION"),
    ("BİTTİ", "DONE"),
    ("BİTİRİYOR", "FINISHING"),
    ("CİHAZ YOK", "NO DEVICES"),
    ("DÜZENLE", "EDIT"),
    ("DÜZENLİYOR", "EDITING"),
    ("DÜŞÜNÜYOR", "THINKING"),
    ("DİNLİYOR", "LISTENING"),
    ("GECİKEN", "OVERDUE"),
    ("GOOOL!", "GOAAAL!"),
    ("KONUŞUYOR", "SPEAKING"),
    ("MAÇ", "MATCH"),
    ("SESSİZ", "MUTED"),
    ("SIRADAKİ", "UP NEXT"),
    ("ÇALIYOR", "PLAYING"),
    ("İZİN BEKLİYOR", "NEEDS PERMISSION"),
    ("5 SAATLİK SINIR", "5-HOUR LIMIT"),
    ("HAFTALIK SINIR", "WEEKLY LIMIT"),
    ("DİSK C:", "DISK C:"),
    ("Boşta", "Idle"),
    ("Canlı", "Live"),
    ("Bağlantı yok", "No connection"),
    ("Bağlı değil", "Not connected"),
    ("Hepsi tamam", "All done"),
    ("Ölçülüyor…", "Measuring…"),
    ("Cihaz", "Device"),
    ("Cihaz yok", "No devices"),
    ("Klavye", "Keyboard"),
    ("Kulaklık", "Headset"),
    ("Oyun kolu", "Gamepad"),
    ("Mouse", "Mouse"),
    ("En düşük pil", "Lowest battery"),
    ("Pil azaldı", "Battery low"),
    ("Pil çok azaldı", "Battery very low"),
    ("Bağlı kablosuz cihaz yok", "No wireless devices connected"),
    // ---- music
    ("Şu an bir şey çalmıyor", "Nothing is playing"),
    ("Bu şarkının sözleri bulunamadı", "No lyrics found for this song"),
    ("Şu an ses çalan uygulama yok", "No app is playing sound"),
    ("Bu uygulamanın sesi ayarlanamıyor", "This app's volume can't be changed"),
    ("Sistem sesleri", "System sounds"),
    ("Duraklat", "Pause"),
    ("Devam et", "Resume"),
    ("Duraklatıldı", "Paused"),
    ("Başlat", "Start"),
    ("Sıfırla", "Reset"),
    ("Başlatmak için tıkla", "Click to start"),
    // ---- Claude
    ("Claude Code bağlı değil", "Claude Code isn't connected"),
    ("Açık Claude Code oturumu yok", "No open Claude Code sessions"),
    ("Ayarlar › Claude Code'a bağla", "Settings › Connect Claude Code"),
    ("Kullanım hesaplanıyor…", "Calculating usage…"),
    ("İlk mesajla 5 saatlik pencere başlar", "The 5-hour window starts with your first message"),
    ("Seni bekliyor", "Waiting for you"),
    ("Hazır", "Ready"),
    ("Tamamlandı", "Done"),
    ("Arıyor", "Searching"),
    ("Okuyor", "Reading"),
    ("Yazıyor", "Writing"),
    ("Düzenliyor", "Editing"),
    ("Düşünüyor…", "Thinking…"),
    ("Komut", "Command"),
    ("Alt ajan", "Subagent"),
    ("Sessiz", "Quiet"),
    ("İzin bekliyor", "Needs permission"),
    // ---- Nova
    ("Nova düşünüyor…", "Nova is thinking…"),
    ("Nova'nın aklı Gemini", "Nova's brain is Gemini"),
    ("Nova'ya sor", "Ask Nova"),
    ("Nova'ya yaz…", "Write to Nova…"),
    ("Nova'ya yaz…  (Enter gönderir, Esc kapatır)", "Write to Nova…  (Enter sends, Esc closes)"),
    ("Bir şey sor", "Ask something"),
    ("Dinliyorum…", "Listening…"),
    ("Konuş, susunca kendim gönderirim", "Talk; I'll send it when you stop"),
    ("Mikrofona bas ya da Ctrl+Alt+Space", "Press the mic or Ctrl+Alt+Space"),
    ("\"Nova\" de ya da mikrofona bas", "Say \"Nova\" or press the mic"),
    ("Çeviri, tarif, kısa bir hesap, kod sorusu…", "A translation, a recipe, a quick sum, a code question…"),
    ("Gemini'yi bağla", "Connect Gemini"),
    ("Ücretsiz API anahtarını Ayarlar › Asistan'a ekle", "Add your free API key in Settings › Assistant"),
    ("Bir istek gönderince burada görünür", "Shows up here once you send a request"),
    ("Önce Ayarlar'dan Gemini API anahtarını ekle", "Add a Gemini API key in Settings first"),
    ("API anahtarı geçersiz", "Invalid API key"),
    ("API anahtarı reddedildi", "API key rejected"),
    ("API anahtarını yapıştır ve Enter'a bas", "Paste the API key and press Enter"),
    ("Cevap anlaşılamadı", "Couldn't read the answer"),
    ("Gemini boş cevap döndü", "Gemini returned an empty answer"),
    ("Gemini kotası doldu, biraz sonra dene", "Gemini quota used up, try again later"),
    ("Gemini şu an çok yoğun, birazdan tekrar dene", "Gemini is busy right now, try again shortly"),
    ("Sesini anlayamadım, bir daha dener misin?", "I couldn't make that out, could you try again?"),
    ("Özetle", "Summarize"),
    ("Düzelt", "Fix"),
    ("Resmî yap", "Make formal"),
    ("Kısalt", "Shorten"),
    ("Açıkla", "Explain"),
    ("Özet", "Summary"),
    ("Çevriliyor…", "Translating…"),
    ("Özetle, düzelt…", "Summarize, fix…"),
    ("Son kopyaladığın metne uygulanır", "Applies to the text you copied last"),
    ("Önce bir metin kopyala, sonra tekrar dene", "Copy some text first, then try again"),
    ("Önce bir metin kopyala, sonra yukarıdan bir işlem seç. Sonuç panoya kopyalanır.", "Copy some text, then pick an action above. The result is copied to the clipboard."),
    ("Panodaki metni", "Clipboard text"),
    ("Panoda metin yok", "No text on the clipboard"),
    ("Aşağıdaki metni çevir: Türkçeyse İngilizceye, başka bir dildeyse Türkçeye. Yalnızca çeviriyi yaz.", "Translate the text below: into English if it's in another language, into Turkish if it's in English. Write only the translation."),
    ("Aşağıdaki metni Türkçe olarak en fazla üç cümleyle özetle. Yalnızca özeti yaz.", "Summarize the text below in English in at most three sentences. Write only the summary."),
    ("Aşağıdaki metnin yazım, noktalama ve dil bilgisi hatalarını düzelt; dilini, anlamını ve biçimini koru. Yalnızca düzeltilmiş metni yaz.", "Fix the spelling, punctuation and grammar of the text below; keep its language, meaning and format. Write only the corrected text."),
    ("Aşağıdaki metni aynı dilde, kibar ve resmî bir üslupla yeniden yaz. Yalnızca yeni metni yaz.", "Rewrite the text below in the same language, in a polite and formal tone. Write only the new text."),
    ("Aşağıdaki metni anlamını koruyarak aynı dilde yaklaşık yarı uzunluğa indir. Yalnızca yeni metni yaz.", "Shorten the text below to about half its length in the same language, keeping its meaning. Write only the new text."),
    ("Aşağıdaki metni (kod, terim ya da paragraf olabilir) Türkçe, sade ve kısa açıkla.", "Explain the text below (code, a term or a paragraph) in English, plainly and briefly."),
    // ---- calendar
    ("Takvim alınıyor…", "Getting the calendar…"),
    ("Etkinlik yok", "No events"),
    ("Yaklaşan bir şey yok", "Nothing coming up"),
    ("Telefonundaki takvim", "Your phone's calendar"),
    ("Google ya da iCloud takviminin gizli iCal adresini ekle;", "Add the secret iCal address of your Google or iCloud calendar;"),
    ("etkinlikler 15 dakikada bir güncellenir.", "events refresh every 15 minutes."),
    ("Bu adres bir iCal takvimi değil", "That address isn't an iCal calendar"),
    ("Takvim adresi https:// ile başlamalı", "The calendar address must start with https://"),
    ("Takvimin gizli iCal adresini yapıştır ve Enter'a bas", "Paste the calendar's secret iCal address and press Enter"),
    ("(Başlıksız)", "(Untitled)"),
    // ---- football
    ("Süper Lig", "Süper Lig"),
    ("Şampiyonlar Ligi", "Champions League"),
    ("Avrupa Ligi", "Europa League"),
    ("Konferans Ligi", "Conference League"),
    ("Premier Lig", "Premier League"),
    ("Dünya Kupası", "World Cup"),
    ("Kupa", "Cup"),
    ("ŞL", "UCL"),
    ("İY", "HT"),
    ("Hz", "Fr"),
    ("Devre arası", "Half-time"),
    ("Maç başladı", "Kick-off"),
    ("Maç bitti", "Full time"),
    ("Maç sonu", "Full time"),
    ("Maç bulunamadı", "Match not found"),
    ("Maç henüz başlamadı", "The match hasn't started yet"),
    ("Maç yok", "No matches"),
    ("Maç yükleniyor…", "Loading the match…"),
    ("Takım yükleniyor…", "Loading the team…"),
    ("Skorlar alınıyor…", "Getting scores…"),
    ("Şu an canlı maç yok", "No live matches right now"),
    ("Takip ettiğin maç yok", "No matches you follow"),
    ("Favori takımının maçı yok", "Your favourite team has no match"),
    ("Ayarlar › Futbol'dan lig ve favori takım seç.", "Pick leagues and favourite teams in Settings › Football."),
    ("Son maçlar", "Recent matches"),
    ("Sıradaki maçlar", "Upcoming matches"),
    ("Kadrolar", "Line-ups"),
    ("Kadrolar henüz açıklanmadı · maçtan ~1 saat önce gelir", "Line-ups not out yet · they come ~1 hour before kick-off"),
    ("İlk 11'ler açıklandı", "Line-ups are out"),
    ("İstatistik yok", "No stats"),
    ("tüm turnuvalar · maça tıkla", "all competitions · click a match"),
    ("Topa sahip olma", "Possession"),
    ("Şut", "Shots"),
    ("İsabetli şut", "Shots on target"),
    ("Korner", "Corners"),
    ("Faul", "Fouls"),
    ("Ofsayt", "Offsides"),
    ("Kurtarış", "Saves"),
    ("Sarı kart", "Yellow card"),
    ("Veri okunamadı", "Couldn't read the data"),
    ("Futbol · MS", "Football · FT"),
    ("MS", "FT"),
    // ---- notifications, todo, notes, clipboard
    ("Bildirim yok", "No notifications"),
    ("Gemini'yi aç", "Open Gemini"),
    ("Gemini'yi aç\tCtrl+Alt+G", "Open Gemini\tCtrl+Alt+G"),
    ("Hesabınla sor · Ctrl+Alt+G", "Ask with your account · Ctrl+Alt+G"),
    ("Google hesabınla, adanın altındaki panelde açılır", "With your Google account, in a panel under the island"),
    ("Gemini, Google hesabınla; API anahtarı gerekmez", "Gemini with your Google account; no API key needed"),
    ("Adanın altındaki panelde açılır; model seçimi sitenin kendisinde", "Opens in a panel under the island; pick the model on the site itself"),
    ("Oturumu kapat", "Sign out"),
    ("Paneldeki Google girişini, çerezleri ve geçmişi siler", "Removes the panel's Google sign-in, cookies and history"),
    ("Kısayol", "Shortcut"),
    ("Gemini panelini açar ya da kapatır", "Opens or closes the Gemini panel"),
    ("Aç", "Open"),
    ("Claude bitirdi", "Claude finished"),
    ("Claude izin bekliyor", "Claude needs permission"),
    ("Dil · Language", "Dil · Language"),
    ("Henüz önemli an yok", "Nothing important yet"),
    ("Goller, kartlar, ilk 11'ler, Claude ve sayaç burada birikir.", "Goals, cards, line-ups, Claude and the timer collect here."),
    ("Temizle", "Clear"),
    ("Yapılacak yok", "Nothing to do"),
    ("Yapılacak ekle…", "Add a to-do…"),
    ("Yazınca tarih ve saat seçersin; zamanı gelince hatırlatırım", "Pick a date and time after typing; I'll remind you when it's due"),
    ("Yapılacak yaz ve Enter'a bas; tarih ve saati sonra seçersin", "Type a to-do and press Enter; pick the date and time next"),
    ("Vazgeç", "Cancel"),
    ("Ekle", "Add"),
    ("Tarih", "Date"),
    ("Saat", "Time"),
    ("Yok", "None"),
    ("Not ekle…", "Add a note…"),
    ("Not yok", "No notes"),
    ("Not yaz…  (Enter kaydeder, Esc kapatır)", "Write a note…  (Enter saves, Esc closes)"),
    ("Aklına geleni hemen yaz; burada kalır.", "Jot down whatever comes to mind; it stays here."),
    ("Sona bir tarih yazarsan o gün hatırlatırım: yarın 14:30 · cuma · 15.12", "End with a date and I'll remind you that day: tomorrow 14:30 · friday · 15.12"),
    ("Yapılacak ekle…  (sona tarih: yarın 14:30 · cuma · 15.12)", "Add a to-do…  (date at the end: tomorrow 14:30 · friday · 15.12)"),
    ("Yapılacak yaz; sona tarih ekleyebilirsin: yarın 14:30 · cuma · 15.12  (Enter)", "Write a to-do; you can end it with a date: tomorrow 14:30 · friday · 15.12  (Enter)"),
    ("Kopyala", "Copy"),
    ("Kopyalandı", "Copied"),
    ("Henüz bir şey kopyalanmadı", "Nothing copied yet"),
    ("Kopyaladığın yazılar ve resimler burada birikir; tıklayınca yeniden kopyalanır.", "Text and images you copy collect here; click one to copy it again."),
    ("Yalnız bellekte tutulur, şifre yöneticilerininkiler alınmaz.", "Kept in memory only; password managers' copies are skipped."),
    // ---- tools
    ("Bilgisayar ve ekran uyumayacak", "The PC and screen won't sleep"),
    ("Kapandı; normal uyku ayarları geçerli", "Off; normal sleep settings apply"),
    ("Açık · uyumaz", "On · won't sleep"),
    ("Açık kalıyor", "Stays open"),
    ("Fareyi istediğin rengin üstüne götür ve Ctrl+Alt+P'ye bas", "Point at the colour you want and press Ctrl+Alt+P"),
    ("Renk kopyalandı", "Colour copied"),
    ("Anlaşılmadı", "Didn't understand"),
    ("İşlemi yaz: 1250 x 1,18  ·  200 + %15  ·  sqrt 2  (Enter)", "Type a sum: 1250 x 1.18  ·  200 + 15%  ·  sqrt 2  (Enter)"),
    ("Kayıt başlatılamadı", "Couldn't start recording"),
    ("Kayıt kaydedilemedi", "Couldn't save the recording"),
    ("Mikrofon açılamadı", "Couldn't open the microphone"),
    ("Ses kaydı kaydedildi", "Voice memo saved"),
    ("Tepe Ses Kayıtları", "Tepe Recordings"),
    ("Bir süre seç ve başla", "Pick a length and start"),
    ("Odaktasın; bitince Nova haber verir", "You're focusing; Nova will tell you when it's over"),
    ("Odak süren bitti, biraz mola ver.", "Focus time is over, take a break."),
    ("Süre doldu", "Time's up"),
    ("Süre doldu. Biraz mola ver.", "Time's up. Take a break."),
    ("Ping", "Ping"),
    ("Açık pencere yok", "No open windows"),
    ("Oyunlar aranıyor…", "Looking for games…"),
    ("Steam ya da Epic'te kurulu oyun bulunamadı", "No games installed on Steam or Epic"),
    ("Tüm araçlar gizli · Ayarlar › Araçlar", "All tools hidden · Settings › Tools"),
    ("Kart yok · Ayarlar › Ana sayfa'dan ekle", "No cards · add some in Settings › Home"),
    ("Ara", "Search"),
    ("Ayarları aç", "Open settings"),
    ("Sistem", "System"),
    // ---- tray menu, taskbar
    ("Ayarlar…", "Settings…"),
    ("Nova'ya yaz", "Write to Nova"),
    ("Nova'ya sesli sor", "Ask Nova by voice"),
    ("Oynat / Duraklat", "Play / Pause"),
    ("Önceki parça", "Previous track"),
    ("Sonraki parça", "Next track"),
    ("Yalnız görev çubuğu", "Taskbar only"),
    ("Yalnız üstte ada", "Island only"),
    ("İkisi birden", "Both"),
    ("Pilleri şimdi yenile", "Refresh batteries now"),
    ("Çıkış", "Exit"),
    ("Yeni pencere", "New window"),
    ("Tüm pencereleri kapat", "Close all windows"),
    ("Pencereyi kapat", "Close window"),
    ("Sabitlemek için: Başlat'ta sağ tık › Görev çubuğuna sabitle", "To pin: right-click it in Start › Pin to taskbar"),
    // ---- settings window
    ("Tepe Ayarları", "Tepe Settings"),
    ("Asistanın: Nova", "Your assistant: Nova"),
    ("Görünüm", "Appearance"),
    ("Tepe nerede ve nasıl görünsün", "Where and how Tepe shows up"),
    ("İçerik", "Content"),
    ("Kapak, sözler ve pil bilgileri", "Cover art, lyrics and battery info"),
    ("Asistan", "Assistant"),
    ("Nova: Gemini ile çalışan sesli asistan", "Nova: a voice assistant powered by Gemini"),
    ("Telefonundaki takvimi adada gör", "See your phone's calendar on the island"),
    ("Claude'un ne yaptığını adada gör", "See what Claude is doing on the island"),
    ("Bağlı kablosuz cihazların pilleri", "Batteries of connected wireless devices"),
    ("Takip ettiğin lig ve takımların canlı skorları", "Live scores of the leagues and teams you follow"),
    ("Sırala ya da kapat; kısayolları yine çalışır", "Reorder or hide; their shortcuts still work"),
    ("Düzen", "Layout"),
    ("Sekmeler, Genel kartlarının sırası ve boyutu; adada hemen görünür", "Tabs, and the order and size of the Home cards; shown on the island right away"),
    ("Başlangıç ve oyun modu", "Startup and game mode"),
    ("Hangi ekranda", "Which screen"),
    ("Ana ekran", "Main screen"),
    ("1. ekran", "Screen 1"),
    ("2. ekran", "Screen 2"),
    ("3. ekran", "Screen 3"),
    ("4. ekran", "Screen 4"),
    ("Nerede gösterilsin", "Where to show"),
    ("İkisi birden: şeritte müzik ve pil, adada her şey", "Both: music and batteries on the strip, everything on the island"),
    ("Görev çubuğu", "Taskbar"),
    ("Üstte ada", "Island at the top"),
    ("Görev çubuğundaki yeri", "Place on the taskbar"),
    ("Saatin yanı", "Next to the clock"),
    ("Sol uç", "Left end"),
    ("Üzerine gelince büyüsün", "Grow on hover"),
    ("Vurgu rengi", "Accent colour"),
    ("Kapak", "Cover"),
    ("Turuncu", "Orange"),
    ("Mavi", "Blue"),
    ("Yeşil", "Green"),
    ("Pembe", "Pink"),
    ("Ada boyutu", "Island size"),
    ("Küçük", "Small"),
    ("Büyük", "Large"),
    ("Göz animasyonları", "Eye animations"),
    ("Dil", "Language"),
    ("Albüm kapağı", "Album cover"),
    ("Görev çubuğu şeridinde", "On the taskbar strip"),
    ("Şarkı sözleri", "Lyrics"),
    ("Adanın Müzik sekmesinde; lrclib.net'ten bulunur", "In the island's Music tab; found on lrclib.net"),
    ("Pil seviyeleri", "Battery levels"),
    ("Düşük pil bildirimi", "Low battery alert"),
    ("%20 ve %10'un altına inince uyarır", "Warns when it drops below 20% and 10%"),
    ("Pano resim belleği", "Clipboard image memory"),
    ("Kopyalanan resimler en çok bu kadar yer kaplar", "Copied images take up at most this much"),
    ("1. Google Takvim ayarlarını aç", "1. Open Google Calendar settings"),
    ("Soldan bir takvim seç › en altta \"iCal biçimindeki gizli adres\" › kopyala", "Pick a calendar on the left › at the bottom \"Secret address in iCal format\" › copy"),
    ("2. Kopyaladığın takvimi ekle", "2. Add the calendar you copied"),
    ("Her takvimin (Aile, Görevler…) adresi ayrı; her biri için tekrarla", "Each calendar (Family, Tasks…) has its own address; repeat for each"),
    ("Panodan ekle", "Add from clipboard"),
    ("Türkiye'deki tatiller", "Holidays in Turkey"),
    ("Samsung telefon", "Samsung phone"),
    ("Samsung Takvim'de etkinlikleri Google hesabındaki takvime kaydet", "In Samsung Calendar, save events to your Google account's calendar"),
    ("Tarayıcıda aç", "Open in browser"),
    ("Gemini API anahtarı", "Gemini API key"),
    ("Gemini API anahtarı kayıtlı", "Gemini API key saved"),
    ("Şifreli saklanır; yalnız soru sorunca kullanılır", "Stored encrypted; used only when you ask something"),
    ("Anahtar ekle", "Add key"),
    ("Anahtarı sil", "Remove key"),
    ("Ücretsiz anahtar al", "Get a free key"),
    ("Google AI Studio açılır", "Opens Google AI Studio"),
    ("\"Nova\" diye seslenince dinlesin", "Listen when you say \"Nova\""),
    ("Uyandırma sözcüğü cihazda tanınır; mikrofon açık kalır", "The wake word is recognised on the device; the mic stays on"),
    ("Cevapları sesli oku", "Read answers aloud"),
    ("Sesli sorulara Türkçe sesle cevap verir", "Answers spoken questions out loud"),
    ("Yazarak sor · sesle sor", "Ask by typing · ask by voice"),
    ("Kısayollar", "Shortcuts"),
    ("Claude Code", "Claude Code"),
    ("Claude Code'a bağla", "Connect Claude Code"),
    ("Hook'ları ~/.claude/settings.json'a ekler", "Adds the hooks to ~/.claude/settings.json"),
    ("Claude bildirimleri", "Claude notifications"),
    ("Bitince ya da izin isteyince haber verir", "Tells you when it finishes or asks for permission"),
    ("Bağlı kablosuz cihaz bulunamadı", "No connected wireless devices found"),
    ("Ligler", "Leagues"),
    ("Bu liglerdeki tüm golleri bildir", "Notify every goal in these leagues"),
    ("Favori takım yok", "No favourite teams"),
    ("Takımları düzenle", "Edit teams"),
    ("Bu takımların golü, maç başı ve maç sonu bildirilir", "Goals, kick-off and full time of these teams are notified"),
    ("Takımları virgülle yaz: Galatasaray, Fenerbahçe, Real Madrid (Enter)", "Type teams separated by commas: Galatasaray, Fenerbahçe, Real Madrid (Enter)"),
    ("Gol efektini dene", "Try the goal effect"),
    ("Adada bir örnek gol oynatır", "Plays a sample goal on the island"),
    ("Oynat", "Play"),
    ("Bir satırdaki araç sayısı", "Tools per row"),
    ("Sekmeler", "Tabs"),
    ("Döşeme boyutu", "Tile size"),
    ("Kaldır", "Remove"),
    ("Sil", "Delete"),
    ("Değiştir", "Change"),
    ("Tamam", "OK"),
    ("Yarım", "Half"),
    ("Tam", "Full"),
    ("Windows ile başlat", "Start with Windows"),
    ("Oyunlarda gizlen ve dur", "Hide and pause in games"),
    ("Tam ekran oyun ya da video açıkken kaybolur, arka planda çalışmaz", "Disappears while a fullscreen game or video is open and stops working in the background"),
    ("Uygulamayı kapat", "Quit the app"),
    ("Tepe ve Nova tamamen kapanır", "Tepe and Nova shut down completely"),
    ("Güncellemeleri denetle: GitHub'daki son sürümü indirip kurar, ayarlar korunur", "Check for updates: downloads and installs the latest version from GitHub, settings are kept"),
    ("Denetle", "Check"),
    ("Güncelle", "Update"),
    ("Güncelle:", "Update to"),
    ("Tepe v{} kuruldu", "Tepe v{} installed"),
    ("Güncelleme tamam; ayarların yerinde", "Update done; your settings are kept"),
    ("İndiriliyor…", "Downloading…"),
    ("Adanın üstündeki Güncelle'ye bas", "Press Update at the top of the island"),
    ("Bekle…", "Wait…"),
    ("Tekrar dene", "Try again"),
    ("denetleniyor…", "checking…"),
    ("en güncel sürüm", "up to date"),
    ("Uykuda / kapalı", "Asleep / off"),
    ("Açık", "On"),
    ("⚡ şarjda", "⚡ charging"),
    // ---- updater
    ("Ayarlar › Genel › Güncelle", "Settings › General › Update"),
    ("Depo gizli; GitHub CLI (gh) kurulu ve giriş yapılmış olmalı", "The repo is private; GitHub CLI (gh) must be installed and signed in"),
    ("Geçici klasör açılamadı", "Couldn't open the temp folder"),
    ("GitHub yanıtı okunamadı", "Couldn't read GitHub's reply"),
    ("Yeni sürüm açılmadı", "The new version didn't start"),
    ("Yeni sürüm başlatılamadı", "Couldn't start the new version"),
    ("İndirilemedi", "Download failed"),
    // ---- todo
    ("Faturayı öde", "Pay the bill"),
    ("Doktor", "Doctor"),
    // ---- added: shelf, modes, permission card, limits
    ("bugünkü iş", "jobs today"),
    ("Boş", "Empty"),
    ("Uygulamalar", "Apps"),
    ("Test ediyor", "Testing"),
    ("Bitiriyor", "Finishing"),
    ("Oku", "Read"),
    ("Düzenle", "Edit"),
    ("Renk", "Color"),
    ("Bağlantı", "Link"),
    ("Kod", "Code"),
    ("Metin", "Text"),
    ("Resim", "Image"),
    ("Bırak, rafta dursun", "Drop it, it stays on the shelf"),
    ("Raftan kaldır", "Remove from shelf"),
    ("Gönder", "Send"),
    ("Taşı", "Move"),
    ("Telefona gönder", "Send to phone"),
    ("İndirilenler", "Downloads"),
    ("Dosyaları adaya sürükle", "Drag files onto the island"),
    ("Buradan istediğin yere sürükle. İndirilenler ve telefondan gelenler de buraya düşer.", "Drag them anywhere from here. Downloads and files from your phone land here too."),
    ("Rafta dururlar; buradan istediğin yere sürükleyip bırakabilirsin.", "They stay on the shelf; drag them from here wherever you like."),
    ("Hiçbiri", "None"),
    ("Tümünü seç", "Select all"),
    ("Süresiz", "No limit"),
    ("Bitir", "End"),
    ("Claude izin istiyor", "Claude wants permission"),
    ("İzin ver", "Allow"),
    ("Reddet", "Deny"),
    ("Cevap vermezsen Claude kendisi sorar", "If you don't answer, Claude will ask itself"),
    ("Ajanda", "Agenda"),
    ("Ayarlar", "Settings"),
    ("Raf", "Shelf"),
    ("Modlar", "Modes"),
    ("İş", "Work"),
    ("Ders", "Study"),
    ("Uyku", "Sleep"),
    ("Oyun", "Gaming"),
    ("Dikkat dağıtanları engelle", "Block distractions"),
    ("Bana yalnız Claude ulaşsın", "Only Claude can reach me"),
    ("Müziğim çalmaya devam etsin", "Keep my music playing"),
    ("kapalı", "off"),
    ("En yüksek", "High"),
    ("En düşük", "Low"),
    ("Dosya", "File"),
    ("Mod yok", "No mode"),
    ("Rafa kondu", "Added to shelf"),
    ("Rafa geldi", "Arrived on shelf"),
    ("kaçırdı", "missed"),
    ("(k.k.)", "(o.g.)"),
    ("(pen.)", "(pen.)"),
    ("Paylaşım penceresi açılamadı", "Couldn't open the share window"),
    ("Tahmini", "Estimated"),
    ("5 saatlik sınır", "5-hour limit"),
    ("Haftalık sınır", "Weekly limit"),
    ("Ekranın tepesinde", "On top of your screen"),
    ("Klasör", "Folder"),
    ("Bulunamadı", "Not found"),
    ("Nereye taşınsın?", "Move to where?"),
    ("Buraya taşı", "Move here"),
    ("Nereye kopyalansın?", "Copy to where?"),
    ("Buraya kopyala", "Copy here"),
    ("Son sürümde tepe.exe yok", "The latest release has no tepe.exe"),
];


/// A line like "Okuyor · src/main.rs": the fixed lead-in pieces are translated,
/// whatever follows the first unknown piece (a file, a command…) is kept verbatim.
pub fn mixed(s: &str) -> String {
    raw(&mixed_plain(s))
}

/// `mixed` without the verbatim mark, for building a longer raw text around it.
pub fn mixed_plain(s: &str) -> String {
    if !en() {
        return s.to_string();
    }
    if s.contains('\n') {
        return s.split('\n').map(mixed_plain).collect::<Vec<_>>().join("\n");
    }
    let mut out = String::new();
    let mut rest = s;
    loop {
        let (piece, tail) = match rest.split_once(" · ") {
            Some((a, b)) => (a, Some(b)),
            None => (rest, None),
        };
        match table().get(piece).map(|v| v.to_string()).or_else(|| template_raw(piece)) {
            Some(v) => out.push_str(&v),
            None => break,
        }
        match tail {
            Some(b) => {
                out.push_str(" · ");
                rest = b;
            }
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// A template's fixed words translated, its `{}` holes (content) left as they are.
fn template_raw(s: &str) -> Option<String> {
    for (from, to) in TEMPLATES {
        if let Some(holes) = matches(s, from) {
            let mut out = String::new();
            let mut it = holes.into_iter();
            for (k, part) in to.split("{}").enumerate() {
                if k > 0 {
                    out.push_str(it.next().unwrap_or(""));
                }
                out.push_str(part);
            }
            return Some(out);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english() {
        set(1);
        assert_eq!(t("Genel"), "Home");
        assert_eq!(t("Odak · 25 dk"), "Focus · 25 min");
        assert_eq!(t("Sürüm 0.7.4 · en güncel sürüm"), "Version 0.7.4 · up to date");
        assert_eq!(t("14:00'de yenilenir · 2 sa 5 dk"), "resets at 14:00 · 2 h 5 min");
        assert_eq!(t("CPU %12 · RAM %40"), "CPU 12% · RAM 40%");
        assert_eq!(t("  Canlı 3"), "  Live 3");
        assert_eq!(t("Bohemian Rhapsody"), "Bohemian Rhapsody");
        assert_eq!(upper("Günaydın"), "GOOD MORNING");
        assert_eq!(month_full(11), "December");
        assert_eq!(t("7 günde 11,5M token · 2423 mesaj"), "11,5M tokens in 7 days · 2423 messages");
        // content is never translated
        assert_eq!(t(&raw("Sessiz")), "Sessiz");
        assert_eq!(upper(&raw("bugün")), raw("BUGÜN"));
        assert_eq!(t(&upper(&raw("bugün"))), "BUGÜN");
        assert_eq!(mixed_plain("Okuyor · Bugün.rs"), "Reading · Bugün.rs");
        assert_eq!(t("5 SAATLİK SINIR · TAHMİNİ"), "5-HOUR LIMIT · ESTIMATED");
        assert_eq!(upper("Yapılacak"), "TO-DO");
        set(0);
        assert_eq!(t("Genel"), "Genel");
        assert_eq!(upper("istek"), "İSTEK");
    }
}

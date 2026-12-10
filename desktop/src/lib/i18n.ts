// Interface language. English is the source; Turkish is applied to the rendered page by replacing whole
// interface strings (text, placeholder, title, aria-label). Chat messages, terminals and the editor are never touched.
export type Lang = "en" | "tr";
const KEY = "dispatch.lang";

const TR: Record<string, string> = {
  // Navigation
  "Home": "Ana sayfa", "Chat": "Sohbet", "Operation": "Operasyon", "Overview": "Genel bakış", "Messages": "Mesajlar", "Tasks": "Görevler",
  "Templates": "Şablonlar", "Agent templates": "Ajan şablonları", "Providers": "Sağlayıcılar", "Extensions": "Uzantılar", "Tools": "Araçlar", "Plugins": "Eklentiler",
  "Brain": "Beyin", "Skills": "Yetenekler", "Memory": "Hafıza", "Boss memory": "Boss hafızası", "Share": "Paylaş", "Export and import": "Dışa ve içe aktar",
  "Servers": "Sunucular", "Settings": "Ayarlar", "Terminal": "Terminal", "Files": "Dosyalar", "Team": "Ekip", "Teams": "Ekipler",
  // Plugins: several accounts
  "Add another account": "Başka hesap ekle", "Account name": "Hesap adı", "Work, Personal…": "İş, Kişisel…", "Check the connection": "Bağlantıyı kontrol et",
  // Memory suggestions
  "Remember this?": "Hafızaya kaydedeyim mi?", "Forget this?": "Bunu unutayım mı?", "Not now": "Şimdi değil", "Saved": "Kaydedildi", "Forget": "Unut", "Forgotten": "Unutuldu",
  "This workspace": "Bu çalışma alanı", "All workspaces": "Tüm çalışma alanları", "Suggestions": "Öneriler", "Suggested": "Önerdi", "Skipped": "Atlandı",
  "Show memory suggestion": "Hafıza önerisini göster", "Memory suggestion": "Hafıza önerisi", "The boss wants to change memory.": "Boss hafızada bir değişiklik yapmak istiyor.",
  "Ask before saving": "Kaydetmeden önce sor", "The boss suggests each change in a popup; nothing is saved until you press Save": "Boss her değişikliği bir baloncukta önerir; sen Kaydet'e basmadan hiçbir şey kaydedilmez",
  "What the boss wants to remember or forget. Nothing here is saved until you press Save.": "Boss'un hatırlamak ya da unutmak istedikleri. Sen Kaydet'e basmadan hiçbiri kaydedilmez.",
  "Ask before saving is off, so the boss writes to memory directly.": "Kaydetmeden önce sor kapalı, boss hafızaya doğrudan yazıyor.", "No suggestions waiting.": "Bekleyen öneri yok.",
  // Settings
  "General": "Genel", "Workspace": "Çalışma alanı", "Change": "Değiştir", "Language": "Dil", "Keyboard shortcuts": "Klavye kısayolları",
  "Interface language. Chats and agent replies are not translated.": "Arayüz dili. Sohbetler ve ajan yanıtları çevrilmez.",
  "Zoom": "Yakınlaştırma", "Zoom in": "Yakınlaştır", "Zoom out": "Uzaklaştır", "Zoom level": "Yakınlaştırma düzeyi", "Zoom in, out, back to 100%": "Yakınlaştır, uzaklaştır, %100'e dön",
  "Size of everything in the window: chat, menus, editor and terminals. Ctrl + and Ctrl - anywhere, Ctrl 0 for 100%.": "Penceredeki her şeyin boyutu: sohbet, menüler, editör ve terminaller. Her yerde Ctrl + ve Ctrl -, %100 için Ctrl 0.",
  "Voice": "Ses", "Other computers": "Diğer bilgisayarlar", "Connect to a computer": "Bir bilgisayara bağlan",
  // Indexing
  "Indexing": "İndeksleme",
  "Dispatch watches and indexes your project's code so agents find things fast. Generated folders are skipped to keep the app smooth; the Files panel still shows them.": "Dispatch, ajanların aradığını hızlı bulması için projenin kodunu izler ve indeksler. Uygulamanın akıcı kalması için üretilen klasörler atlanır; Dosyalar paneli bunları yine de gösterir.",
  "Skipped in this project": "Bu projede atlananlar",
  "No folders are skipped in this project.": "Bu projede atlanan klasör yok.",
  "always skipped": "her zaman atlanır",
  "in .gitignore": ".gitignore içinde",
  "build output": "derleme çıktısı",
  "your rule": "senin kuralın",
  "Watch it": "İzle",
  "Always watched": "Her zaman izlenenler",
  "Also skip": "Ayrıca atla",
  "Folder name or path (e.g. build, apps/web/dist)": "Klasör adı veya yol (ör. build, apps/web/dist)",
  // Common actions
  "Save": "Kaydet", "Cancel": "İptal", "Close": "Kapat", "Remove": "Kaldır", "Delete": "Sil", "Edit": "Düzenle", "Add": "Ekle",
  "Create": "Oluştur", "Start": "Başlat", "Stop": "Durdur", "Restart": "Yeniden başlat", "Resume": "Devam et", "Send": "Gönder",
  "Open": "Aç", "Back": "Geri", "Next": "İleri", "Done": "Bitti", "Retry": "Tekrar dene", "Copy": "Kopyala", "Copied": "Kopyalandı",
  "Search": "Ara", "Refresh": "Yenile", "Install": "Kur", "Uninstall": "Kaldır", "Update": "Güncelle", "Enable": "Aç", "Disable": "Kapat",
  "Connect": "Bağlan", "Disconnect": "Bağlantıyı kes", "Import": "İçe aktar", "Export": "Dışa aktar", "Rename": "Yeniden adlandır",
  "Dismiss": "Kapat", "Choose": "Seç", "Browse": "Gözat", "Test": "Test et", "Apply": "Uygula", "Reset": "Sıfırla", "Clear": "Temizle",
  "Loading…": "Yükleniyor…", "Checking…": "Kontrol ediliyor…", "Saving…": "Kaydediliyor…", "Working": "Çalışıyor", "Idle": "Boşta",
  "Stopped": "Durduruldu", "Running": "Çalışıyor", "Ready": "Hazır", "Error": "Hata", "Unknown": "Bilinmiyor", "None": "Yok",
  "On": "Açık", "Off": "Kapalı", "Yes": "Evet", "No": "Hayır", "Default": "Varsayılan", "Auto": "Otomatik", "Custom": "Özel",
  // Home / operations
  "New chat": "Yeni sohbet", "New operation": "Yeni operasyon", "Start operation": "Operasyonu başlat", "Previous operations": "Önceki operasyonlar",
  "Resume this operation?": "Bu operasyona devam edilsin mi?", "Current agents will stop.": "Mevcut ajanlar duracak.",
  "Resume this operation": "Bu operasyona devam et", "Switch workspace?": "Çalışma alanı değiştirilsin mi?", "Switch": "Değiştir",
  "Enlist": "Ajan ekle", "Enlist agent": "Ajan ekle", "Dismiss agent": "Ajanı çıkar", "Save as template": "Şablon olarak kaydet",
  "Template name": "Şablon adı", "Chats": "Sohbetler", "Agents": "Ajanlar", "Boss": "Boss", "Change boss": "Boss'u değiştir",
  // Providers
  "Signed out": "Oturum kapalı", "Installed": "Kurulu", "Not installed": "Kurulu değil", "Not found on this computer": "Bu bilgisayarda bulunamadı",
  "Sign in": "Giriş yap", "Sign out": "Çıkış yap", "Open to sign in": "Giriş için aç", "Repair": "Onar", "Check for updates": "Güncellemeleri denetle",
  "Refresh models": "Modelleri yenile", "Show details": "Ayrıntıları göster", "Hide details": "Ayrıntıları gizle", "Up to date": "Güncel",
  "Custom AI": "Özel AI", "Provider name": "Sağlayıcı adı", "Server URL": "Sunucu adresi", "Model ID": "Model kimliği", "API key": "API anahtarı",
  "Icon": "Simge", "Save provider": "Sağlayıcıyı kaydet", "Test connection": "Bağlantıyı test et", "Detected": "Bulunan",
  "Saved globally": "Tüm çalışma alanları için kaydedildi", "Remove this provider?": "Bu sağlayıcı kaldırılsın mı?",
  "Search icons…": "Simge ara…", "No icons found.": "Simge bulunamadı.", "Only for hosted servers": "Yalnızca uzak sunucular için",
  "Saved · leave empty to keep": "Kayıtlı · korumak için boş bırak", "Local": "Yerel", "Remote": "Uzak", "Key": "Anahtar",
  // Tabs
  "Open folder…": "Klasör aç…", "New tab without a folder": "Klasörsüz yeni sekme", "Start without a folder": "Klasör seçmeden başla", "Click to load the scene": "Sahneyi yüklemek için tıkla", "Press a key": "Bir tuşa bas", "Stop test": "Testi durdur", "We hear you": "Seni duyuyoruz", "No sound yet. Speak into the microphone": "Henüz ses yok. Mikrofona konuş", "Microphone input level": "Mikrofon ses seviyesi", "Context": "Bağlam", "From cache": "Önbellekten", "New input": "Yeni giriş", "Free": "Boş", "Last reply": "Son cevap", "Cache hits": "Önbellek isabeti", "Session": "Oturum", "Session cost (API price)": "Oturum maliyeti (API fiyatı)", "Session time": "Oturum süresi", "Lines changed": "Değişen satır", "5-hour limit": "5 saatlik limit", "Weekly limit": "Haftalık limit", "Compact conversation": "Sohbeti sıkıştır", "New tab": "Yeni sekme", "Close tab": "Sekmeyi kapat", "Open a project in a new tab": "Projeyi yeni sekmede aç",
  "Open a folder": "Bir klasör aç", "Open folder": "Klasör aç", "Recent workspaces": "Son çalışma alanları", "Projects": "Projeler",
  // Templates
  "Name": "Ad", "Description": "Açıklama", "Provider": "Sağlayıcı", "Model": "Model", "Effort": "Efor", "Role": "Rol",
  "Approvals": "Onaylar", "New template": "Yeni şablon", "Duplicate": "Çoğalt",
};

let lang: Lang = (() => { try { return localStorage.getItem(KEY) === "tr" ? "tr" : "en"; } catch { return "en"; } })();
export const getLang = () => lang;
export function setLang(next: Lang) { try { localStorage.setItem(KEY, next); } catch {} location.reload(); }

const SKIP = ".xterm, .monaco-editor, .md, .msg, .message, .bubble, pre, code, textarea, [contenteditable], [data-no-i18n]";
const ATTRS = ["placeholder", "title", "aria-label"];

function swap(value: string | null): string | null {
  // Never return an unchanged value: setting it again fires the observer again, forever (Model, Terminal, Boss).
  if (!value) return null;
  const trimmed = value.trim(); const hit = TR[trimmed];
  return hit && hit !== trimmed ? value.replace(trimmed, hit) : null;
}
function translateNode(node: Node) {
  if (node.nodeType === Node.TEXT_NODE) {
    const parent = node.parentElement; if (!parent || parent.closest(SKIP)) return;
    const next = swap(node.nodeValue); if (next && next !== node.nodeValue) node.nodeValue = next;
    return;
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return;
  const el = node as Element; if (el.closest(SKIP)) return;
  for (const a of ATTRS) { const next = swap(el.getAttribute(a)); if (next) el.setAttribute(a, next); }
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (n.nodeType === Node.ELEMENT_NODE) { const e = n as Element; if (e.matches(SKIP)) continue; for (const a of ATTRS) { const next = swap(e.getAttribute(a)); if (next) e.setAttribute(a, next); } }
    else translateNode(n);
  }
}
export function startI18n() {
  document.documentElement.lang = lang;
  if (lang === "en") return;
  translateNode(document.body);
  new MutationObserver(records => {
    for (const r of records) {
      if (r.type === "characterData") translateNode(r.target);
      else if (r.type === "attributes" && r.target instanceof Element && r.attributeName && ATTRS.includes(r.attributeName)) { const next = swap(r.target.getAttribute(r.attributeName)); if (next) r.target.setAttribute(r.attributeName, next); }
      else r.addedNodes.forEach(translateNode);
    }
  }).observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ATTRS });
}

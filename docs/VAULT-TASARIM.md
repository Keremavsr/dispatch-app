# Dispatch kasası (vault): tasarım

Dispatch hafızasını tek bir Markdown kasasına bağlayan mod. Fikirler avenoxai/avenoxbeyin (MIT) projesinden uyarlandı; Python kodu alınmadı, davranış önce JS olarak yazıldı, 0.2.1'den beri Rust'ta: `native/src/back/vault*.rs` (eski JS yalnızca testler için `desktop/old-core` içinde; aşağıdaki `.cjs` adları onun dosyaları). Uyarlanan dosyaların başında kaynak notu, `desktop/THIRD_PARTY_LICENSES.md` içinde lisans metni var.

## 1. Temel karar
- **Kasa modu global ayardır, varsayılan kapalı.** Kapalıyken kod yolu bugünküyle aynıdır: boss istemi bayt bayt aynı, MCP araç listesi aynı (testle). Fatih ve diğer kullanıcılar hiçbir şey görmez.
- **Kaynak Markdown, indeks türetilmiş.** Kasa düz Markdown (Obsidian'da açılır). İndeks kasanın dışında, silinse yeniden kurulur.
- **Tek kasa, çok proje.** Her çalışma alanı kasadaki bir proje klasörüne bağlanır (avenox Kapı). Projeler arası okuma ayrı izin gerektirmez; hepsi aynı kasada.

## 2. Avenox'tan alınan / bilerek alınmayan
| Alınan | Dispatch biçimi |
|---|---|
| Markdown kaynak, JSON ya da düz YAML frontmatter (`kind`, `visibility`, `validity`, `review_at`, `supersedes`, `project`, `revision`) | `vault.cjs` ayrıştırıcı; `visibility: private` aramaya ve isteme girmez, `validity: rejected` ve `supersedes` ile emekli olan not düşer |
| Açılış hafızası: Core, Kurallar, Last-Session, Threads, Journal; tabanlı bütçe (Kurallar %40, Last-Session %15, Threads %12, Core %8); kural kırpılırken önce `**neden:**` gider, yarım kural yok; Threads yalnız aktif bölüm; Journal yalnız en yeni giriş; Last-Session yalnız en üst kart | L0 boss istemi (bölüm 4) |
| `[kapsam: x]` etiketli kural yalnız x projesinde | aynı ayrıştırma; etiketsiz ve `genel` her yerde |
| SHA-256 ile not düzenleme: `old` tam bir kez eşleşmeli, CRLF korunur, atomik yazma, eski baytların yedeği | `memory_note_edit` |
| Receipt (iş sonucu): `event_id` ile tekrar denemede aynı sonuç, değişen içerik çakışma | `daily/YYYY-MM-DD.md` içinde `<!-- receipt:<hash> -->` işaretli bölüm (Obsidian'da günlük tek dosya) |
| recap, task (revision), triage, audit (yakın kopya, eskime, `review_at`), companion-compact (açık komutla, kelimesi kelimesine `Arsiv/<Dosya>-YYYY-MM.md`) | MCP araçları, hepsi okuma ya da onaylı yazma |
| Gözlem (çıkarım) onay akışı, ders adayı | avenox'un 8 haneli kodu ve ayrı defteri yerine Dispatch'in mevcut onay penceresi (askBeforeSave) |
| Türkçe katlama (ı→i, ş→s) ve basit ek kırpıcı, BM25 | `node:sqlite` FTS5 (Dispatch'te zaten kullanılıyor, yeni ikili bağımlılık yok) |

0.1.26'da bilerek alınmayanlar 0.1.27'de yeniden incelendi. Karar:

| Avenox parçası | 0.1.27 kararı | Neden |
|---|---|---|
| Çoklu cihaz | **Alındı, farklı biçimde** (`vault-sync.cjs`, bölüm 10.1) | Avenox'ta senkron kodu yok, yalnız git önerisi belgesi var (MULTI-MACHINE). Kerem'in Mac'i gelince kasa iki bilgisayarda aynı kalmalı; git senkronu yazıldı, avenox'un `.gitignore`/`merge=union` önerileri içine alındı. `devices` planlayıcısı (iCloud, Obsidian Sync kademeleri) alınmadı. |
| Yakala (capture) | **Alındı, sade hali** (`vault-capture.cjs`, `dispatch beyin ekle`, bölüm 10.2) | Hızlı not gerçek bir ihtiyaç. Kısayol penceresi, tarayıcı sayfası ve video indirme, müzik tanıma alınmadı: indirme işini Grab aracı, sesli girişi Dispatch'in ses kısayolu görüyor. |
| Çoklu istemci kancaları ve köprü | **Alındı: Claude Code ve Codex** (`vault-hooks.cjs`, bölüm 10.3) | Dispatch içinde gerek yok (boss istemi ve MCP var), ama Dispatch dışında açılan oturumlar kasayı görmüyordu. Kanca komutu Dispatch'in kendi CLI'ı. Antigravity, OpenCode, Pi, OpenBot alınmadı: Kerem'de agy başsız çalışıyor ve kancaya ihtiyaç duymuyor; aynı yapıyla sonra eklenebilir. |
| chat-trace | **Alındı, farklı biçimde** (bölüm 10.3) | Avenox ajana özet yazdırmak için ipucu sayar. Burada model çağrılmaz: Stop / SessionEnd kancası oturumun transkriptinden istem sayısını, ilk istemi ve düzenlenen dosyaları çıkarır, `daily/` içine oturum başına bir blok yazar. İpucu sayacı ve eski oturumları geri aktarma (backfill) alınmadı. |
| Jev (danışman) | Alınmadı | Kasanın üstünde zaten bir model var: boss. Jev'in OpenRouter yolu kasa içeriğini dış sağlayıcıya gönderir; bu yeni bir veri riski. |
| Web (yerel web görünümü) | Alınmadı | Brain paneli (beyin-arayuz) ve Obsidian aynı işi görüyor; telefon için Dispatch Mobile var. Ayrı bir yerel HTTP sunucusu yeni bir saldırı yüzeyi olur. |
| Güncelleyici | Alınmadı | Dispatch'in electron-updater'ı var. |
| Onay penceresi kodu | Alınmadı | Dispatch'in öneri penceresi (askBeforeSave) aynı işi görüyor. |
| Yazma kanıtı veritabanı (`writes.sqlite3`) | Alınmadı | Her yazma SHA kontrollü ve yedekli; senkron açıksa git geçmişi de her değişikliğin kaydı. |
| Niyet günlüğü | Alınmadı | Atomik yazma (geçici dosya + yeniden adlandırma) ve yedek aynı korumayı veriyor. |
| Paralel oturum işareti (`.presence/`) | Alınmadı | Kasaya her oturumda dosya yazar ve git'te gürültü yapar; Dispatch kendi ajanlarını zaten görüyor. |
| Emojili numaralı klasör adları | Alınmadı | Kerem'in düzeni Türkçe ve düz. |

## 3. Kasa düzeni (`vaultPath`, Kerem için `C:\Users\kerem\Beyin`)
```
Ana/            Core.md, Kurallar.md, Kurallar-Detay.md, Threads.md, Last-Session.md, Journal.md, hafiza/, Arsiv/
projeler/<ad>/  Core.md, Kurallar.md, Kararlar.md, Olgular.md, Threads.md, Last-Session.md, hafiza/, Arsiv/
knowledge/      index.md, dersler/, kaliplar/, kavramlar/
daily/          YYYY-MM-DD.md (iş sonucu kayıtları)
gorevler/       <id>.md (kind: task, revision)
kisiler/        <ad>.md (kind: person)
gozlemler/      onaylanan çıkarımlar (kind: inference)
Arsiv/          biten ve park edilen
```
Eski Dispatch varlıkları (`project.jsonl`, `global.jsonl`) her varlık için bir not olur: `hafiza/<ad>.md`, frontmatter'da `kind` (= entityType), `summary`, `pinned`; gövdede gözlemler madde madde, ilişkiler `[[wikilink]]`. Böylece `create_entities` gibi eski araçlar kasada da çalışır ve Obsidian grafiğinde görünür. `kind: lesson` ya da `pattern` olan not (ya da `knowledge/dersler`, `knowledge/kaliplar` altındaki not) "diğer projelerden dersler" bölümüne girer.

## 4. Ayarlar ve boss istemi
- Global (`memory-global.json`): `vaultEnabled` (false), `vaultPath`, `vaultCompanionDir` ("Ana"), `vaultBudgetTokens` (3000), `sharedBudgetTokens` (400, 0 kapatır). `askBeforeSave` kasa yazımlarında da geçerli.
- Proje (`<ws>\.dispatch\memory-project.json`): `vaultProject` (kasadaki proje adı; boşsa klasör adı önerilir), `instructionBlock` (CLAUDE.md/AGENTS.md yönetilen bölümü açık mı).
- L0 sırası: Ana (Core, kapsamı süzülmüş Kurallar, Last-Session üst kartı, Threads aktif, Journal son giriş) + proje (Core, Kurallar, Last-Session üst kartı, Threads aktif) tek bütçede tabanlarla; ardından ayrı bütçeyle `## Lessons from other projects` (sabitlenen önce, sonra en yeni; `- <ad> [<tür>, <proje>]: <özet>`). Bütçe aşılınca kesilen yerde "[kırpıldı: <yol> dosyasını oku]" işareti.
- Çift yükleme önlemi: sağlayıcı Claude ise ve çalışma alanının CLAUDE.md'si bir kasa dosyasını `@` ile içe aktarıyorsa o dosya L0'a ikinci kez konmaz.

## 5. MCP araçları (eski adlar korunur)
Kapalı modda liste bugünküyle aynı. Kasa modunda: `memory_search` (kasa geneli; `project`, `kind` süzgeci; not yolu, en yakın başlık, satır numaralı eşleşmeler), `memory_open` (varlık adı ya da not yolu; içerik + sha256), `memory_overview`, eski yazma araçları (varlık notlarına), ve yeni `memory_note_create`, `memory_note_edit`, `memory_session_card` (Last-Session'da yalnız kendi kartı), `memory_receipt`, `memory_recap`, `memory_task` (create/update, revision), `memory_learn` (ders/kalıp notu), `memory_observation`, `memory_triage`, `memory_audit`, `memory_compact` (önce prova). Onay açıkken her yazma önce öneri olur; onay anında SHA yeniden kontrol edilir, not arada değiştiyse uygulanmaz.

## 6. Claude dışı ajanlar
Proje ayarı açıksa Dispatch, çalışma alanının `CLAUDE.md` ve `AGENTS.md` dosyalarına `<!-- dispatch-vault:start -->` ... `<!-- dispatch-vault:end -->` arasında kasa yollarını ve okuma sırasını yazar. İşaretlerin dışına dokunmaz; ayar kapanınca yalnız blok silinir.

## 7. Göç (`vault-migrate.cjs`, arayüz düğmesi ve `node desktop/electron/vault-migrate.cjs`)
1. **Plan (`--dry-run`)**: son çalışma alanları + elle verilen klasörler taranır; her adım (taşı, dönüştür, junction, satır düzelt) ve çakışmalar (aynı ad, git'te izlenen `beyin/`, kasada var olan dosya) listelenir. Hiçbir şey yazılmaz.
2. **Yedek**: dokunulacak her dosya kasa dışına kopyalanır (`C:\Users\kerem\Beyin-yedek-<tarih>`), yanına adım listesi (`manifest.json`, her dosyanın SHA'sı).
3. **Uygula**: (a) `project.jsonl` ve `global.jsonl` varlıkları `projeler/<ad>/hafiza/` ve `Ana/hafiza/` notlarına; (b) çalışma alanındaki `beyin/` → `projeler/<ad>/`, yerinde junction (olmazsa yönlendirme dosyası ve CLAUDE.md'deki `@beyin/...` satırlarının kasa yoluna çevrilmesi); (c) `~/.claude/beyin/` → `Ana/`, yerinde junction. `.dispatch` içindeki eski JSONL silinmez, kasa modu kapanınca eski hafıza aynen çalışır.
4. **Geri al (`--rollback <manifest>`)**: junction'lar kaldırılır, dosyalar yedekten yerine döner; göçten sonra kasada değişmiş dosyalar silinmez, `Arsiv/geri-alma-<tarih>/` altına alınır.
Testler yalnız geçici klasörde sahte veriyle. Kerem'in gerçek verisinde boss çalıştırır.

## 8. Aşamalar (her biri test + commit)
1. Çekirdek: `vault.cjs` (yollar, frontmatter, katlama/kök, SQLite indeks ve chokidar ile güncelleme, not okuma/düzenleme/oluşturma, varlık↔not).
2. L0 istem + `promptText()` (kapalıyken bayt bayt aynı testi) + engine bağlantısı.
3. MCP araçları + onay akışı.
4. Göç: plan, yedek, uygula, geri al (sahte veriyle test).
5. Arayüz: Memory görünümünde kasa modu, yol, proje eşleme, göç düğmesi (plan → onay → uygula).
6. CLAUDE.md/AGENTS.md yönetilen bölüm.

## 9. Uygulamada netleşenler
- Git'te izlenen `beyin/` taşınmaz: dosyalar depoda kalır, `projeler/<ad>` depodaki `beyin/`'e junction olur; indeks junction'ları izler. Plan her proje için seçilen yolu yazar.
- Çift yükleme önlemi yolları gerçek yola çözer (junction dahil): `~/.claude/CLAUDE.md` junction üzerinden `Ana/` dosyalarını içe aktarıyorsa Claude boss'ta o dosyalar L0'a ikinci kez girmez.
- Sır süzgeci (`secretFilter`) kasa modunda varsayılan açık: parola, token, anahtar kalıbı görülen not, receipt, görev ve gözlem yazılmaz.
- Göçte bütün JSONL varlıkları `hafiza/` altına girer (beyin dosyalarıyla çakışsa da); `memory_audit` yakın kopyaları listeler.
- `node:sqlite` (FTS5) kurulu Dispatch.exe'de (Electron 45.2.3) `ELECTRON_RUN_AS_NODE` ile doğrulandı; yüklenemezse aynı arama düz JS BM25 ile çalışır.
- Geri alma, göçten sonra yapılan değişiklikleri korur: taşınan klasör tüm yeni dosyalarıyla geri gider; göçün yazdığı ve sonradan düzenlenen not `Arsiv/geri-alma-<tarih>/` altına kopyalanır.
- Claude Code, CLAUDE.md'deki `@beyin/...` proje dışına (kasaya) çözülünce içe aktarmayı `~/.claude.json` içinde `projects[<yol>].hasClaudeMdExternalIncludesApproved` true değilse sessizce atlar (12 Ara 2026, gerçek kurulumda görüldü). Göç, `beyin/`'i bağlanan (junction ya da depoya bağlı) her proje için bu alanı ve `hasClaudeMdExternalIncludesWarningShown`'ı true yapar; planda ayrı adımdır. Anahtar ileri bölülü yoldur, sürücü harfinin iki biçimi de varsa ikisi güncellenir, kayıt yoksa büyük harfli tek kayıt eklenir. Günlüğe dosyanın kopyası değil yalnız bu iki alanın önceki değerleri yazılır (dosyada MCP anahtarları olabilir, Claude Code ona sürekli yazar); geri alma onları geri koyar, göçün eklediği kayıt silinir (Claude Code içine kendi alanını yazdıysa yalnız iki alan çıkar). Dosya yoksa ya da JSON bozuksa dokunulmaz, uyarı verilir. Kasa modunu sonradan açmak junction kurmadığı için bu ayar yalnız göçte yapılır.

Bilinen sınır: avenox'taki gibi kapsam bir güvenlik duvarı değil, kaza korumasıdır; kabuğu olan ajan kasa dosyasını doğrudan okuyabilir. Arama kelime tabanlıdır, anlam araması yoktur.

## 10. 0.1.27 ekleri: senkron, hızlı not, kancalar
Üçü de kasa modu kapalıyken boştadır: IPC "Vault mode is off" der, senkron çalışmaz, kuyruk bekler, kancalar sessiz çıkar. Ayarlar ve durum kasanın dışında, Dispatch klasöründe (`~/.dispatch`).

### 10.1 Senkron (`vault-sync.cjs`, varsayılan kapalı)
- Ayar `vault-sync.json`: `enabled` (false), `remote` (Kerem'in kendi deposu; içinde parola ya da token olan adres reddedilir), `branch` (main), `auto` (false), `intervalMinutes` (15, en az 5), `allowSecrets`. Son çalışmanın sonucu `vault-sync-status.json`.
- Bir tur: yereldeki değişiklik commit edilir → `fetch` → `merge` → `push`. Dispatch git uzağını `dispatch` adıyla ekler, başka uzaklara dokunmaz. Kasada `.git` yoksa kurar; `core.autocrlf false` (Windows notu Mac'e bayt bayt gider).
- Kasaya yazılan iki yönetilen blok (işaretlerin dışı kullanıcının): `.gitignore` (`.dispatch/`, Obsidian'ın çalışma alanı dosyaları, geçici dosyalar) ve `.gitattributes` (Last-Session, Journal, Kararlar ve `daily/*.md` için `merge=union`, yani iki bilgisayarın eklediği satırların ikisi de kalır; `Arsiv/` bayt bayt).
- **Çakışma:** sessizce bir taraf seçilmez. Bu bilgisayarın sürümü yerinde kalır, öteki sürüm yanına `<ad>.cakisma-YYYYMMDD-HHMMSS.md` olarak yazılır ve ikisi birlikte gönderilir. Birinde silinip ötekinde değişen dosyada değişen içerik kalır. Kopya silinene kadar durumda listelenir.
- **Gizli bilgi süzgeci:** satır farkı değil içerik taranır. Her commit'ten önce (yerel değişiklik, otomatik ya da çakışmalı birleştirme sonucu; birleştirme `--no-commit` ile durdurulup taranır, sonra commit edilir) index'teki yeni ve değişen bloblar; push'tan önce sabitlenen tek commit'in uzakta olmayan bütün blobları (`rev-list --objects <sha> --not <uzak>`: ilk commit, elle yapılan ve birleştirme commit'leri dahil) `findSecret` ile taranır ve taranan commit kimliği gönderilir (`<sha>:refs/heads/<dal>`), arada HEAD değişse de. Aynı dosyanın yayımlanmış sürümünde (ya da birleştirmenin iki ebeveyninde) zaten olan satır yeniden sayılmaz. UTF-8 metin olarak okunamayan içerik (ikili dosya, 32 MB üstü) da durdurur. Bloblar en çok 64 MB'lık partilerle okunur, çok sayıda büyük not geçerli senkronu durdurmaz. Eşleşme varsa hiçbir şey commit edilmez ya da gönderilmez; durumda dosya, satır ve tür görünür, değer görünmez. Kullanıcı inceleyip izin verirse o satırın ya da ikili içeriğin özeti (`allowSecrets`) geçer. Kerem'in kasasında ilk çalıştırmada bir satır böyle duracak: `projeler/Kerem Avşar/Kararlar.md` satır 16 (`token:` kalıbı).
- **Klasör bağlantıları senkrona girmez.** Windows'ta git junction'ın içine girer; `projeler/Kerem CV` gibi kendi deposu olan klasör kasa deposuna kopyalanırdı. Kasadaki her bağlantı (derinlik sınırı yok, bağlantının içine girilmez) `.git/info/exclude` içine yazılır ve durumda `excluded` olarak görünür. Dışlama zaten izlenen dosyayı kapsamadığı için ayrıca sınır denetimi var: HEAD, index, öteki bilgisayardan gelen ağaç ve gönderilecek aralıktaki her commit'in ağacı (yalnız uç değil) taranır; bağlantıyla eşleştirme, bağlantıyı tutan klasörün gerçek harf kuralıyla yapılır (`vault.cjs` `caseInsensitive`; harf duyarlı APFS ya da NTFS klasöründe `Projeler/x` ile `projeler/x` ayrıdır); bağlantı altındaki yol, bağlantının kendisi ya da başka depo (gitlink) varsa senkron `state: 'boundary'` ile durur ve hangi yolun izlenmesinin bırakılacağını söyler (`git rm -r --cached`). Gelen ağaçta yalnız öteki tarafın eklediği ya da değiştirdiği yol sayılır; değişmeyen yol birleştirmede silme olarak geçer, bağlantının içine hiçbir şey yazılmaz. O projeler kendi depolarıyla eşitlenir; Mac'te o depolar ayrıca klonlanıp göç aracıyla bağlanır.
- Bir turda aynı anda bir çalışma; commit ve birleştirme kasanın yazma kilidi altında (Dispatch'in başka yazımları bekler), ağ adımları kilidin dışında. Push reddedilirse (öteki bilgisayar arada gönderdiyse) en çok üç kez çek-birleştir-gönder.
- Mac kurulumu: Mac'te kasa klasörü boş açılır, aynı uzak adres girilir, ilk tur her şeyi çeker. İki ayrı kasa da birleşebilir (`--allow-unrelated-histories`); aynı adlı dosyalar çakışma kopyasıyla kalır.

### 10.2 Hızlı not (`vault-capture.cjs`, `dispatch beyin ekle`)
- Not, o günün `daily/YYYY-MM-DD.md` dosyasındaki `## Gelen kutusu` bölümüne işaretsiz görev satırı olur: `- [ ] 14:03 · <proje> · <metin> <!-- yakala:<id> -->`. Obsidian'da kutucuk işaretlenince ayıklanmış sayılır. Gizli bilgi süzgeci yazmadan önce çalışır.
- CLI: `dispatch beyin ekle "<not>" [--proje <ad>] [--file <yol>|-] [--no-wait]`. Proje verilmezse bulunduğu klasörün `memory-project.json`'undaki `vaultProject`. CLI kasaya kendisi yazmaz: isteği `~/.dispatch/vault-inbox/<id>.json` olarak bırakır, uygulama kasanın kilidi ve süzgeciyle yazar, CLI cevabı 4 saniye bekler. Uygulama kapalıysa not kuyrukta kalır, açılınca yazılır. Uygulama her istek sürümünü önce kendine ayırır (`<ad>.<sıra>-<alınma>-<rastgele>.<pid>.claimed` olarak yeniden adlandırır) ve yalnız ayırdığı sürümü bitirir: kanca arada aynı isteğin yenisini yazarsa yenisi dokunulmadan kuyrukta kalır. Sahiplik dosya zamanına değil addaki kayda bakar: sahibi çalışan bir sürecin ayırdığı istek başka bir sürece geçmez (aynı istek iki kez işlenmez); sahibi kapanmışsa ya da sahip onu bir saatten önce almışsa (yeniden kullanılan süreç numarasına karşı) devralınır; devralan yeni bir alınma zamanı yazar, böylece kendisi de hemen devralınmaz. Önceki sürümlerin yarım kalmış ayırma adları da okunur ve devralınır. Reddedilen istek (gizli bilgi, boş metin) kendi sahip adıyla `vault-inbox/rejected/` altına sebebiyle gider, metindeki gizli değer maskelenir; geçici hata (kilit meşgul) isteği yeni ve benzersiz bir adla (sahip 0) geri bırakır, hiçbir yolun üzerine yazmaz; sonraki turda eski sürüm yenisinden önce işlenir.

### 10.3 Kancalar ve oturum izi (`vault-hooks.cjs`, `dispatch beyin hook`)
- Kullanıcı açar (varsayılan kapalı). Claude Code: `~/.claude/settings.json` (ya da `$CLAUDE_CONFIG_DIR`) içine SessionStart, Stop, SessionEnd; Codex: `~/.codex/hooks.json` (ya da `$CODEX_HOME`) içine SessionStart, Stop. Komut: `"<Dispatch>/resources/bin/dispatch" beyin hook <olay> --client <istemci>`.
- Yazmadan önce dosyanın kopyası yanına alınır (`settings.json.dispatch-yedek-<zaman>`); kullanıcının öteki ayarları ve kancaları korunur; bozuk JSON'a dokunulmaz; ikinci kurulum kopya eklemez. Kurulum, dosyanın önceki baytlarını ve var olup olmadığını `~/.dispatch/vault-hooks-state.json`'a ayar dosyası yazılmadan önce (bekleyen kayıt olarak) yazar, yazma bitince kaydı kapatır. Bir istemcide hata çıkarsa o çağrının değiştirdiği dosyalar geri alınır: dosya hâlâ tam olarak kurulumun yazdığı baytlardaysa eski baytlarına döner, arada kullanıcı bir ayar kaydettiyse yalnız Dispatch'in kancaları çıkar, kullanıcının ayarı ezilmez; yarıda kalmış bekleyen kayıt sonraki kurulum ya da kaldırmada dosyaya bakılarak toparlanır. Kaldırma: dosya kurulumdan beri değişmediyse önceki baytlar aynen geri gelir (kurulum dosyayı oluşturduysa dosya silinir); arada kullanıcı düzenlediyse yalnız Dispatch'in kayıtları çıkar, kullanıcının düzenlemesi ve kurulumdan önce var olan olay listeleri (boş olanlar dahil) kalır. Codex'te kancaların çalışması için `config.toml`'da `[features] hooks = true` gerekir; Dispatch o dosyayı yalnız okur ve eksikse durumda söyler.
- SessionStart: kasa yolu, okunacak notların yolları (Ana ve klasörün projesi: Core, Kurallar, Last-Session, Threads) ve hızlı not komutu. Not içeriği değil, yalnız yollar.
- Stop / SessionEnd: oturumun izi kuyruğa girer (oturum başına tek istek, her olayda yenilenir); uygulama transkriptten istem sayısını, ilk istemi (160 karakter, maskelenmiş) ve düzenlenen dosyaları çıkarıp oturumun başladığı günün `daily/` dosyasına oturum başına bir blok yazar (`<!-- oturum:<istemci>:<özet> -->`); sonraki olay aynı bloğu yeniden yazar. Model çağrılmaz.
- Sessiz kalınan durumlar: Dispatch'in kendi başlattığı ajanlar (`DISPATCH_AGENT`), Claude'un SDK / `-p` çalışmaları (`CLAUDE_CODE_ENTRYPOINT=sdk-*`), Codex `exec` oturumları, hiç istem yazılmamış oturum, kasa modu kapalı. Kanca hiçbir durumda oturumu bozmaz (her hata sessizce 0 ile çıkar).
- ⚠ Codex'in SessionStart çıktısını Claude ile aynı `hookSpecificOutput.additionalContext` biçiminde okuduğu avenox'un belgesine dayanıyor; canlı Codex oturumunda denenmedi.

### 10.4 IPC (arayüz için, `vault-ext.cjs`; preload'da `window.dispatch.vaultExt`)
| Kanal | Preload | Döner |
|---|---|---|
| `vault-sync:status` | `syncStatus()` | `{ enabled, remote, branch, auto, intervalMinutes, vault, repo, running, last: { ok, state, message, committed, pulled, pushed, conflicts, secretHits, excluded, at } }` |
| `vault-sync:settings` | `syncSettings(patch)` | durum |
| `vault-sync:run` | `syncRun()` | turun sonucu (`state`: ok, off, secret, boundary, error; `secretHits`, `boundary: [{ path, reason }]`, gönderilen commit `sent`) |
| `vault-sync:allow` | `syncAllow(hashes)` | durum; `secretHits[].hash` |
| `vault-capture:add` | `captureAdd({ text, project? })` | `{ status, path, id, day }`; proje verilmezse sekmenin kasa projesi |
| `vault-capture:list` | `captureList({ days?, project? })` | işaretsiz notlar `[{ path, line, day, time, project, text, id }]` |
| `vault-capture:done` | `captureDone({ path, id, done? })` | notu işaretler ya da işareti kaldırır |
| `vault-capture:inbox` | `captureInbox()` | `{ waiting, rejected: [{ file, kind, text, project, error, at }] }` |
| `vault-capture:dismiss` | `captureDismiss(file)` | reddedilen isteği siler |
| `vault-hooks:status` | `hooksStatus()` | `{ claude: { file, installed, events }, codex: { file, installed, events, hooksFeature, config } }` |
| `vault-hooks:install` | `hooksInstall(clients?)` | `{ claude?: { file, changed, backup }, codex?: …, status }` |
| `vault-hooks:uninstall` | `hooksUninstall(clients?)` | aynı |

Olay: `vault-ext` (`{ sync }` bir senkron turundan sonra, `{ capture }` kuyruk bir şey yazınca). Mobil sınıflaması `electron/mobile/coverage.json`'da (hızlı not ve senkron durumu `todo`).

## 11. Bilinen sınırlar
Bunlar bilerek kabul edildi; her birinin yanında nedeni var.
- **Harici git yazarıyla eşzamanlı commit.** Senkron, kasanın Dispatch kilidini tutarken index'i tarar ve commit eder; aynı anda kasada elle `git add` çalıştıran başka bir araç bu kilidi tanımadığı için tarama ile commit arasında index'i değiştirebilir. Kabul edildi, çünkü gönderilmeden önce sabit commit'in bütün içeriği ve her commit ağacı yeniden taranır; harici yazar yalnız yerel commit'i etkileyebilir, gizli bilgi ya da bağlantı içeriği uzağa yine çıkmaz.
- **Son okuma ile yeniden adlandırma arasındaki milisaniye penceresi.** Not düzenleme, arşivleme ve kuyruk dosyaları SHA ile yeniden okunup atomik yeniden adlandırmayla yazılır; okumayla adlandırma arasında başka bir sürecin (Obsidian, elle düzenleme) yazdığı içerik kaybolabilir. Kabul edildi, çünkü işletim sistemleri dosya içeriğine karşılaştır-ve-değiştir sunmuyor; pencere milisaniye düzeyinde ve her yazmadan önce eski baytların yedeği alınıyor.
- **Karma harf duyarlı bağlama noktaları.** Harf kuralı klasör başına bir kez, yolun bütün harfleri ters çevrilerek yoklanır ve önbelleğe alınır; kasanın içinde harf duyarlılığı farklı bir birim ya da klasör bağlanmışsa ya da kural çalışırken değişirse eski kural kullanılabilir. Kabul edildi, çünkü bu düzen Kerem'in Windows ve varsayılan macOS kurulumunda yok; senkron ayrıca bağlantıyı tutan klasörün kuralını kendi yoklar.

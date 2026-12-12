# Dispatch kasası (vault): tasarım

Dispatch hafızasını tek bir Markdown kasasına bağlayan mod. Fikirler avenoxai/avenoxbeyin (MIT) projesinden uyarlandı; Python kodu alınmadı, davranış `desktop/electron/vault*.cjs` içinde JS olarak yeniden yazıldı. Uyarlanan dosyaların başında kaynak notu, `desktop/THIRD_PARTY_LICENSES.md` içinde lisans metni var.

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

Bilerek alınmayanlar: çoklu istemci kancaları ve köprü (Dispatch zaten boss istemini ve MCP'yi kendisi kuruyor), Jev, çoklu cihaz, web, yakala, güncelleyici, chat-trace, onay penceresi kodu, yazma kanıtı veritabanı (`writes.sqlite3`), niyet günlüğü (yerine yedek + atomik yeniden adlandırma), emojili numaralı klasör adları (Kerem'in düzeni Türkçe ve düz). Gerekçe: bunlar avenox'un kendi başına çalışan ürün olmasından doğan ihtiyaçlar; Dispatch'te aynı işi uygulamanın kendisi görüyor.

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

Bilinen sınır: avenox'taki gibi kapsam bir güvenlik duvarı değil, kaza korumasıdır; kabuğu olan ajan kasa dosyasını doğrudan okuyabilir. Arama kelime tabanlıdır, anlam araması yoktur.

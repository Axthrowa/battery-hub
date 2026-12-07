# Battery Hub 0.5 — Akıllı Yardımcı: geliştirme planı

Tarih: 2026-12-07 · Dal: `plan-0.4.0` üzerinden · Durum: taslak, onay bekliyor

## 1. Amaç

Uygulamanın içine bir **Yardımcı** eklenecek. Görevleri:

1. Bağlı kablosuz cihazları **kendi bulur**.
2. Okuyucusu olmayan cihazlarda pil baytını **kendi öğrenir**. Kullanıcıdan "bu değer doğru mu?" onayı beklemeden, cihazı izleyerek öğrenir.
3. Her okunan yüzdenin **ne kadar doğru olduğunu ölçer**. Şüpheli değeri kartta öyle gösterir; uyarı göndermez.
4. **Markayı ve modeli** kendi çözer.
5. Cihazın **resmini bulur, indirir, PNG'ye çevirir** ve karta ekler.

### Gerçekçi sınırlar

Bu sınırlar baştan kabul edilmeli; plan bunlara göre kuruldu:

- **Yüzde %100 garanti edilemez.** Yardımcı her okumaya bir *güven puanı* verir. "Emin" demek, bağımsız kanıtların aynı yöne gösterdiği anlamına gelir.
- **Cihaza komut göndermek risklidir.** [hid.rs](../src-tauri/src/devices/hid.rs) içinde belgelenmiş gerçek bir olay var: Ajazz okuyucusunun gönderdiği `0xF7` çerçeveleri bir Aula alıcısını susturdu. Bu yüzden otomatik öğrenme **yalnızca okur**. Cihaza yalnızca katalogda kayıtlı, bilinen sorgular gönderilir.
- **Sıradan 2.4G alıcılar** (`2.4G Wireless Receiver`) gerçek modeli çoğu zaman söylemez. Bu durumda model ancak bir topluluk kaydından ya da kullanıcıdan gelebilir.
- **Ürün resimleri telif kapsamındadır.** Resimler yalnızca yerel önbellekte tutulur, uygulamayla dağıtılmaz. Kaynak her zaman markanın kendi sitesi ya da Wikimedia olur; bu kural zaten [images.rs](../src-tauri/src/images.rs) içinde var.

## 2. Bugün elimizde olanlar

İstenen parçaların çoğu dağınık hâlde zaten var. Plan bunları birleştiriyor; sıfırdan yazmıyor.

| Parça | Nerede | Durum |
|---|---|---|
| Satıcı protokol okuyucuları (Razer, Logitech, Ajazz, Aula, SteelSeries, Corsair, HyperX, Soundcore, bilinen kulaklıklar) | `src-tauri/src/devices/*.rs`, `known.rs` | Çalışıyor |
| Standart HID pil alanı (descriptor) | `hid_battery.rs`, `hid_descriptor.rs` | Çalışıyor; tahmin taraması 0.4.0'da pil sayfalarıyla sınırlandı |
| Windows / BLE pil değeri | `windows_battery.rs`, `ble_gatt.rs` | Çalışıyor |
| Bağlı ama okunamayan cihaz listesi | `wireless_inventory.rs` | Çalışıyor ("Algılandı · pil verisi yok") |
| Elle öğretme (Cihaz Ekle) | `discover.rs` + `learned.rs` | Yalnızca *feature* raporlarını, iki kez örnekleyerek tarıyor |
| Donmuş değer tespiti | `learned.rs::note_observation` | Yalnızca öğretilmiş cihazlarda |
| Şarj iddiasının denetimi | `charge.rs` | Çalışıyor |
| Güven rozeti | `trust.rs`, `TrustBadge.tsx` | Okuyucu türüne bakıyor; değerin kendisine bakmıyor |
| İmzalı topluluk kataloğu | `remote_catalog.rs`, `catalog/device-locations.json` | Altyapı hazır, **katalog boş (0 kayıt)** |
| Rapor ve paylaşım rölesi | `report.rs`, `scripts/report-relay/worker.js` | Çalışıyor |
| Yerel ürün kataloğu | `public/device-catalog.json` | **Yalnızca 5 kayıt** |
| Resim bulma + PNG'ye çevirme + önbellek | `images.rs`, `image_db.rs`, `useAutoArtwork.ts` | Az sayıda marka sitesi + Wikimedia |
| Marka tespiti | `brand.rs` | 35 VID'lik sabit tablo + metin kuralları |

## 3. Eksik taraması

Bulgular kod okumasından ve 2026-12-04 tarihli cihaz raporundan geliyor (`battery-hub-device-report-1796403946.json`). Önem sırasına göre dizildi.

### Doğruluk

1. **Okunan değerin makul olup olmadığına bakılmıyor.** 45'ten 1'e bir anda düşen ya da saatlerce kıpırdamayan bir değer, okuyucu "güvenilir" ise sorgusuz gösteriliyor. Donma tespiti yalnızca öğretilmiş cihazlarda var.
2. **Kaynaklar birbiriyle karşılaştırılmıyor.** Aynı cihazı hem Windows hem satıcı protokolü okuyabiliyor. `merge.rs` bunlardan birini seçiyor ama aradaki farkı hiç ölçmüyor.
3. **Bilinen kulaklık modelleri hiç donanımda denenmedi** (`known.rs` başlığında yazıyor). Bu modellerin rozeti doğru biçimde "Doğrulanmadı", ama denenmeleri için bir yol yok.
4. *(0.4.0'da düzeltildi)* Genel HID taraması fare hareket baytlarını pil sanıyordu. OpenRazer ölçeği de yanlış okunuyordu (100'ün altındaki ham değer doğrudan yüzde sayılıyordu).

### Kimlik (marka ve model)

5. **Yerelleştirilmiş genel üretici adları süzülmüyor.** Türkçe Windows'ta `(Standart sistem aygıtları)` kartta marka diye yazıyor; ekran görüntüsünde F108Pro kartında görülüyor. `brand.rs` testi yalnızca İngilizce `Standard system devices` biçimini biliyor.
6. **Taklit VID'ler güvenilir sayılıyor.** F108Pro Dongle `05AC` (Apple) VID'ini kullanıyor; bu yüzden kartta Apple logosu çıkıyor. Ucuz çevre birimlerinde başka birinin VID'ini kullanmak yaygın.
7. **Bluetooth cihazlarında sürücü sağlayıcısı marka sanılıyor.** `windows_battery.rs` `SPDRP_MFG` alanını okuyor. Bluetooth Eller Serbest profilinde bu alan Microsoft'u gösteriyor; bu yüzden TF-Y01 kulaklık "Microsoft" diye görünüyor.
8. **VID tablosu küçük.** 35 kayıt var; diğer her şey metin tahminine kalıyor. Çevrimdışı bir USB üretici veritabanı (`usb.ids`) yok.
9. **Marka etiketi büyük/küçük harfi bozuyor.** `YXT`, kartta `Yxt` olarak görünüyor.

### Öğrenme

10. **Cihaz Ekle yalnızca feature raporlarını tarıyor.** Rapordaki YXT (`FF00`, Input 0x05) ve F108 (`FFFF`, Input 0x05) gibi pili *input* raporunda gönderen alıcılar hiç aday çıkarmıyor.
11. **İki örnek yetersiz.** "İki okumada aynı kaldı" kanıtı, sabit bir yapılandırma baytını da aday yapıyor. Zaman içindeki davranış (yavaş düşüş, şarjda artış) hiç kullanılmıyor.
12. **Topluluk kataloğu boş.** Paylaşım rölesi var, imzalı katalog var, ama paylaşılan kayıtları kataloğa taşıyan bir süreç yok.

### Görseller

13. **Resim kaynakları az marka sitesiyle sınırlı.** Diğer markalar yalnızca Wikimedia'ya düşüyor; o da çevre birimlerinde nadiren bir şey buluyor.
14. **Kullanıcı aday resimler arasından seçemiyor.** Uygulama ilk bulduğunu alıyor; resim yanlışsa elle yükleme dışında çare yok.
15. **Arka plan temizlenmiyor.** Beyaz zeminli JPEG resimler koyu kartta kutu gibi duruyor.

### Genel

16. **0.4.0 işleri commit edilmedi** (61 dosya). Autogenerated izin dosyaları ile gerçek değişiklikler karışık duruyor.
17. **Gerçek cihaz raporlarından tekrar oynatma testi yok.** Rapor formatında descriptor'lar var ama testlerde fixture olarak kullanılmıyor.

## 4. Mimari: Yardımcı'nın dört motoru

```
            ┌──────────── poll (mevcut) ─────────────┐
 okuyucular → merge → [C] Doğruluk denetçisi → snapshot → UI / bildirim
                 ↑               ↑
     [A] Kimlik çözücü   [B] Pasif öğrenici ──→ learned.rs
                 ↓
     [D] Görsel hattı → image_db (PNG) → kart
```

### A. Kimlik çözücü — `devices/identity.rs` (yeni)

Kaynaklar güven sırasıyla kullanılır. Her sonuç kaynağını ve güvenini taşır; mevcut `identity_confidence` alanı genişletilir.

1. Satıcı protokolünün söylediği model (Aula UUID, HID++ adı, Razer).
2. Yerel katalog donanım kimliği (`device-catalog.json`).
3. Bluetooth adı / Windows kapsayıcı (container) adı.
4. Topluluk kataloğundaki ad.
5. ~~Çevrimdışı `usb.ids` üretici adı.~~ **Faz 1'de vazgeçildi:** ucuz 2.4G alıcıların VID'i `usb.ids` içinde çip üreticisine kayıtlıdır (`258A` SINO WEALTH, `3554` CompX). Bu adlar perakende marka değildir; `credible_manufacturer` onları zaten bilerek reddediyor.
6. HID metinleri.

Kurallar:

- **Genel üretici adları süzülür**, yerelleştirilmiş biçimleri de dahil. İlk liste: `Standart sistem aygıtları`, `Standardsystemgeräte`, `Dispositivos del sistema estándar`, `Стандартные системные устройства`. Hepsi `brand.rs` testine eklenir.
- **VID–metin çelişkisi:** VID bir markayı, ürün metni başka bir şeyi söylüyorsa ve PID o marka için bilinmiyorsa, VID kanıt sayılmaz. Örnek: `05AC` VID'i ile `F108Pro Dongle` adı.
- **Bluetooth'ta `SPDRP_MFG` marka kaynağı değildir.** Değer `Microsoft`, `Generic` ya da bir sürücü sağlayıcısıysa atlanır.
- Marka etiketi raporlanan büyük/küçük harfi korur (`YXT`).

### B. Pasif öğrenici — `devices/autolearn.rs` (yeni)

Bugünkü Cihaz Ekle akışının otomatik ve **yalnızca okuyan** sürümü.

1. **Aday bulma:** Okuyucusu olmayan, `wireless_inventory` içinde "algılandı" görünen her alıcının vendor sayfası koleksiyonları (`≥ 0xFF00`) izlemeye alınır. Feature raporları `get_feature_report` ile, input raporları kesme (interrupt) uç noktasından pasif olarak okunur. **Cihaza hiçbir şey yazılmaz.**
2. **Gözlem:** Her (rapor ID, bayt ofseti) için zaman serisi tutulur. Bellekte en fazla 64 aday; diske yalnızca özet yazılır.
3. **Puanlama:** Bir bayt pil gibi davranıyorsa puan kazanır:
   - değeri 0–100, 0–255 ya da az basamaklı (1–5, 1–10) bir aralıkta kalıyor;
   - kullanım sırasında yavaş ve tek yönlü düşüyor (saatte birkaç puan, ani sıçrama yok);
   - kablo takılınca artıyor. Şarj sinyali aynı rapordaki bir bit, Windows güç olayı ya da `charge.rs` kararından gelir;
   - fare hareketi ya da tuşla birlikte değişmiyor (hareket raporlarıyla korelasyon yok);
   - komşu baytlar sayaç ya da checksum gibi davranmıyor.
4. **Aşamalar:** `izleniyor → aday → muhtemel → doğrulandı`.
   - *Muhtemel* aşamada kartta "≈ %62 · öğreniyor" gösterilir; bildirim gönderilmez.
   - *Doğrulandı* için iki koşuldan biri gerekir: en az bir tam deşarj/şarj yönü değişimi ve en az 6 saatlik gözlem, **ya da** kullanıcının tek tıkla onayı.
5. Doğrulanan konum mevcut `learned::add` ile kaydedilir; okuma tarafı değişmez.
6. Kullanıcı isterse konum topluluğa paylaşılır (bkz. E).

### C. Doğruluk denetçisi — `devices/plausibility.rs` (yeni)

Mevcut `Trust`, değerin kendisine bakan bir **güven puanı** ile tamamlanır. Puan 0–100 arasıdır ve bir gerekçe listesi taşır. Denetçi her poll'da `merge` sonrasında çalışır ve geçmişi `samples.rs` / `history.rs` içinden okur.

| Kontrol | Etki |
|---|---|
| Kaynak türü (mevcut `Trust`) | taban puan: proven 90, documented 70, standard 75, taught 80, autolearn 60 |
| Ani sıçrama: şarj yokken kısa sürede 15 puandan fazla düşüş, ya da kabloda olmadan artış | −40, "beklenmedik sıçrama" |
| Kaynaklar arası fark 10 puandan fazla | iki okumanın da puanı düşer, en güvenilir olan seçilir, fark gerekçeye yazılır |
| Donma: kullanımdayken uzun süre aynı değer | `learned.rs` kuralı tüm kaynaklara genellenir |
| Bilinen sabitler (her poll 1, 2 ya da 100) | −50 |
| Deşarj hızı cihazın kendi geçmişinden çok farklı | −20 |

Sonucun kullanımı:

- **Puan 50'nin altındaysa:** kartta yüzde soluk gösterilir ve yanında "emin değil" rozeti olur; düşük pil bildirimi, MQTT/webhook "low" olayı ve tepsi rengi bu okumayla tetiklenmez. `notify.rs` bugün `unverified` için bunu zaten yapıyor; aynı yol kullanılır.
- Gerekçe, İstatistik penceresinde gösterilir.
- Yerel API'ye `confidence` alanı eklenir. Bu yeni bir alan olduğu için `schema` sürümü değişmez.

### D. Görsel hattı — `images.rs` / `image_db.rs` genişletmesi

1. **Kaynak listesi veriye taşınır.** `CATALOGS` sabiti, Shopify / sitemap / og:image kalıplarıyla birlikte paketlenen bir JSON'a taşınır. Yeni marka eklemek kod değişikliği gerektirmez.
2. **En fazla 3 aday toplanır.** Her biri `match_cost` ile puanlanır.
3. **Normalleştirme:** JPEG/WebP → PNG dönüşümü zaten var. Buna eklenecekler:
   - kenarlardaki düz beyaz ya da açık zemin flood-fill ile saydam yapılır; yalnızca kenar pikselleri tek renkliyse uygulanır;
   - saydam kenarlar kırpılır;
   - 256 px kare tuvale ortalanır.
4. **Kartta resim seçici.** Resim butonu açılınca adaylar küçük resim olarak listelenir. Seçilen resim kaydedilir; diğerleri önbellekte kalır. Otomatik resim yalnızca sağ üstteki küçük çerçevede durur (0.4.0'da yapıldı).
5. Bulunamayan resim bugünkü gibi bir hafta boyunca tekrar aranmaz.

### E. Topluluk döngüsü

1. Paylaşılan öğrenme kayıtları `report-relay` üzerinden gelir (altyapı mevcut).
2. Yeni bir `scripts/build_locations.py` betiği aynı `VID:PID:sayfa:rapor:ofset` için en az **3 bağımsız** kayıt arar. Bulduğu kayıtları `catalog/device-locations.json` için öneri olarak üretir. Bakımcı inceler ve `tauri signer sign` ile imzalar; imzalama otomatik yapılmaz.
3. Uygulama, imzalı kataloğu mevcut `remote_catalog.rs` ile alır.

### Yardımcı arayüzü

Ayarlara ya da başlığa bir **Yardımcı** paneli eklenir. Her cihaz için şunlar gösterilir:

- durum: okunuyor / öğreniyor (ilerleme) / onay bekliyor / doğrulandı / okunamıyor;
- kimlik ve kaynağı ("Bluetooth adından", "USB kimliğinden");
- güven puanı ve gerekçesi;
- resim adayları;
- düğmeler: "Bu değer doğru", "Yanlış, unut", "Rapor gönder".

## 5. Fazlar

Her faz tek başına yayınlanabilir. Her fazın sonunda Rust ve vitest testleri geçmeli, ve en az bir gerçek cihaz raporu replay testine eklenmeli.

| Faz | Kapsam | Ana dosyalar | Bitti sayılır |
|---|---|---|---|
| **0 — Temizlik** ✅ | 0.4.0 değişikliklerini commit et; bulgu 5, 7 ve 9'u düzelt | `brand.rs`, `windows_battery.rs` | F108 kartında "(Standart sistem aygıtları)" yok; TF-Y01 Microsoft değil |
| **1 — Kimlik çözücü** ✅ | Ödünç VID kuralı (`05AC`), Apple ürün adı kuralları. `usb.ids` ve ayrı `identity.rs` gerekmedi | `brand.rs` | F108 Apple görünmüyor |
| **2 — Replay testleri** ✅ | Raporun `hid` bölümü fixture olur; her rapor genel kurallarla, sorunlu olanlar ayrıca sınanır | `src-tauri/tests/fixtures/reports/*.json`, `devices/replay_tests.rs` | 0.4.0 YXT %1 hatası geri gelirse test kırılıyor (denendi) |
| **3 — Doğruluk denetçisi** ✅ | Sıçrama ve kaynak çelişkisi kontrolü, `confidence` alanı, "Emin değil" rozeti, bildirim/tepsi/API `low` kapısı. Donma ve sabit değer kontrolü bilerek yok: gerçekten %1'de duran cihazın uyarısını susturur | `plausibility.rs`, `merge.rs`, `reading.rs`, `api.rs`, `DeviceGrid.tsx` | Sıçrama ve çelişki senaryoları testte doğru puanı alıyor |
| **4 — Pasif öğrenici** ✅ (feature raporları) | Yalnızca descriptor'ın bildirdiği Feature raporları, yalnızca vendor sayfaları, okuyucusu olmayan ve seviyesi olmayan cihazlar. 6 saat içinde en az 2 düşüş + şarjda artış gören tek bayt `learned` kaydına girer. Input raporları ertelendi: cihaz onları kendiliğinden nadiren gönderir, sürekli dinleyen bir iş parçacığı gerekir | `autolearn.rs`, `hid_descriptor.rs`, `poll.rs` | Puanlama testlerle sınandı; gerçek cihazda doğrulama bekliyor |
| **5 — Görsel hattı** ✅ (zemin temizleme) | Kenara bağlı açık zemin saydam, boş kenar kırpılır; diskteki eski resimler bir kez temizlenir. 3 aday + seçici ve JSON kaynak listesi yapılmadı: güvenilir kaynak (markanın kendi sitesi) zaten tek resim veriyor, diğer adaylar Wikimedia'dan gelir ve çevre birimlerinde çoğunlukla yanlıştır. Kullanıcı kendi resmini ve renk varyantını zaten seçebiliyor | `image_db.rs` | Beyaz zeminli resim saydam PNG olarak kaydediliyor (testli) |
| **6 — Yardımcı paneli** ✅ | Başlıktaki düğmeden açılan panel: her cihaz için okunuyor (yüzde + güven) / emin değil (gerekçe) / öğreniyor (izlenen bayt, düşüş, şarj, saat) / öğrenme durduruldu / pil baytı yok / okunamıyor; cihaz raporu düğmesi; 5 dil. "Bu değer doğru / yanlış" düğmeleri ve resim adayları yapılmadı: onay, öğrenilen kaydı zaten kalıcı yapan `learned` akışıyla çakışır | `AssistantModal.tsx`, `commands.rs` (`assistant_status`), `autolearn.rs` (`status`) | Her cihazın durumu ve gerekçesi panelde görünüyor |
| **7 — Topluluk döngüsü** ✅ (araçlar) | Relay her öğrenilmiş cihaza gönderen etiketi ekler (`SENDER_SALT` ile HMAC; istemci kendi etiketini koyamaz). Öneri betiği en az 3 farklı gönderen ve cihaz için 3/4 uzlaşma arar, katalogdaki cihazı değiştirmez, `--write` ile ekler ve sürümü artırır; imzayı release iş akışı atar. İlk kayıt topluluk paylaşımı gelince eklenecek | `report-relay/worker.js`, `scripts/build_locations.py`, `RELEASE.md` | Kurallar testli; katalog hâlâ boş |

Sıra gerekçesi: Faz 0–2 ucuz ve bugünkü hataları kapatıyor. Faz 3, Faz 4'ün temeli: öğrenici "muhtemel" kararını denetçinin puanıyla veriyor. Görseller bağımsız; istenirse paralel yürür.

## 6. Riskler

| Risk | Önlem |
|---|---|
| Otomatik öğrenme yanlış baytı kabul eder | Yalnızca okuma; çok koşullu puan; "muhtemel" aşamasında bildirim yok; yön değişimi kanıtı şartı |
| Pasif okuma CPU ya da pil tüketir | Yalnızca okuyucusuz alıcılar izlenir; aday sayısı sınırlı; cihaz uykudayken gözlem durur; örnekleme en sık 5 dakikada bir |
| Bilinmeyen cihaza GET_FEATURE gönderilir | Yalnızca descriptor'ın bildirdiği Feature raporları; okumadan hemen sonra iki kez kaybolan cihaz kalıcı olarak bırakılır; Ayarlar > Genel'de "Cihazları kendiliğinden öğren" kapatılabilir. Sıfır değil: GET_FEATURE standart bir istek olsa da kötü yazılmış bir firmware'i bir kez takabilir |
| Öğrenme yeniden başlatmada sıfırlanır | İzleme serisi `autolearn.json` içinde saklanır (cihaz başına en çok 200 nokta) |
| Gerçek düşüş "emin değil" görünür | Düşüşten sonra seviye 3 okuma boyunca ±3 içinde kalırsa düşüş kabul edilir; kısmi anlık görüntüler pencereye eklenmez. Kalan: denetçinin penceresi bellekte, yeniden başlatmada sıfırlanır |
| Bluetooth sürücüsünün "Microsoft" adı marka olur | Hem Windows pil yolunda hem AEP envanterinde, adında Microsoft/Surface/Xbox geçmeyen cihazlarda atılır |
| Zemin temizleme ürünün açık renkli kenarını siler | Yalnızca zemin rengine ±6 yakın pikseller silinir. Kalan: zeminle aynı renkteki ürün kenarı yine silinebilir |
| Input raporu okumak diğer uygulamaların girdisini çalar | Windows'ta HID okuma paylaşımlıdır, rapor kaybolmaz. Yine de pilot cihazda doğrulanacak |
| Resim telif sorunu | Resimler yalnızca yerelde tutulur; kaynak marka sitesi ya da Wikimedia; dağıtılmaz |
| Topluluk kaydı kötü niyetli olur | Kayıtlar yalnızca veri içerir; en az 3 bağımsız kayıt; insan incelemesi; imza; sürüm geri alınamaz (mevcut kural) |
| Gizlilik | Paylaşım açık onaya bağlı; seri numarası ve yol paylaşılmaz (`report.rs` kuralı korunur) |

Riskler sıfıra inmez: hiçbir değişiklik gerçek donanımda denenmedi; testler yalnızca kayıtlı raporlar ve sentetik serilerle yapıldı.

## 7. Açık kararlar

1. Otomatik öğrenilen değer ilk gösterimde **yüzde olarak mı** görünsün ("≈ %62 · öğreniyor"), yoksa doğrulanana kadar **gizli mi** kalsın?
2. "Doğrulandı" için kullanıcı onayı **hiç istenmesin mi**, yoksa tek tıklık onay her zaman sunulsun mu?
3. ~~`usb.ids` paketlensin mi?~~ Kapandı: hayır (bkz. A.5).
4. Topluluk kataloğunu **kim imzalayacak**? Bugünkü anahtar güncelleyici anahtarıyla aynı.

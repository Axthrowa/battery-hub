# Cihaz protokolleri: pil verisi, sürücüler ve ayarlar

Bu belge, Battery Hub'ın okuduğu ve okuyabileceği kablosuz farelerin, klavyelerin, kulaklıkların ve hoparlörlerin pil bilgisini nasıl verdiğini anlatır. Üreticilerin sürücülerinin nasıl çalıştığını ve cihaz ayarlarının (DPI, yoklama hızı, ışık) nasıl yazılıp nereye kaydedildiğini de anlatır.

İki tür bilgi var, her bölümde hangisi olduğu yazıyor:

- **Kodda olan:** Battery Hub bugün bunu yapıyor; kaynak dosyası `src-tauri/src/devices/` altında belirtilmiş.
- **Aday:** Bu markalar henüz okunmuyor. Bilinen çip ailesine, üreticinin yazılımına veya açık kaynak araçlara dayanan değerlendirme; donanımda denenmedi.

## 1. Pil verisinin geldiği yollar

Bir cihazın pil yüzdesi bilgisayara beş yoldan biriyle gelir. Battery Hub hepsini sırayla dener.

| Yol | Ne zaman | Battery Hub'da |
|---|---|---|
| HID rapor tanımlayıcısında standart pil alanı (Battery System sayfası `0x85` veya Generic Device Controls `Battery Strength`) | Bazı fareler ve klavyeler, çoğu kablolu/USB alıcılı cihaz | `hid_battery.rs`: tanımlayıcı okunur, alanın tam bitleri okunur |
| Bluetooth LE Battery Service (`0x180F`, Battery Level `0x2A19`, 0–100) | BLE fareler, klavyeler, kulaklıkların çoğu | `ble_gatt.rs` (WinRT GATT) |
| Windows'un Bluetooth pil özelliği (SetupAPI / AEP) | Klasik Bluetooth kulaklık ve hoparlörler; HFP üzerinden `AT+IPHONEACCEV` veya Battery Level göstergesi gönderenler | `windows_battery.rs` |
| Üreticiye özel HID komutu (feature/output raporu gönder, cevabı oku) | 2.4 GHz alıcılı oyun fareleri ve kulaklıkları | Marka modülleri: `logitech.rs`, `razer.rs`, `ajazz.rs`, `aula.rs`, `known.rs` motoru |
| Üreticiye özel Bluetooth RFCOMM servisi | Telefon uygulamasıyla konuşan hoparlör ve kulaklıklar | `soundcore_rfcomm.rs` |
| Üretici uygulamasının yerel API'si (yedek) | G HUB veya iCUE açıkken, Battery Hub'ın kendisi soramadığı cihazlar | `ghub.rs`: G HUB'ın `127.0.0.1:9010` WebSocket'i (alt protokol `json`), yalnızca `GET /devices/list` ve `GET /battery/<id>/state`. `icue.rs`: iCUE SDK v4 `CDPI_BatteryLevel`; DLL (`iCUESDK.x64_2019.dll`) paketle gelmez, kullanıcı exe'nin yanına koyarsa ve deneysel cihazlar açıksa yüklenir. İkisi de doğrudan okumanın altında sıralanır; aynı cihaz tek kart olur |
| İmzalı sorgu kuralları (`device-queries.json`) | Yeni bir modelin pil sorgusu, uygulama sürümü beklemeden | `rules.rs` + `remote_queries.rs`: tek istek (output/feature), cevapta desen, seviye baytı ve aralığı, isteğe bağlı şarj ve kapalı baytı. Dosya updater anahtarıyla imzalı; bilinmeyen alan ve düşük sürüm reddedilir. Yalnızca takılı ve özel okuyucusu olmayan cihazlara uygulanır. Biçim: `RELEASE.md` |

Hiçbiri tutmazsa iki yedek yol var:

- **Bayt taraması:** Pil taşıması beklenen koleksiyonlarda yapılır (`hid_battery.rs`).
- **Otomatik öğrenme:** Bağlı ama okunamayan bir alıcının yalnızca kendi tanımladığı feature raporları altı saat boyunca izlenir. Pil gibi davranan tek bayt varsa yeri kaydedilir (`autolearn.rs`). Cihaza hiçbir şey yazılmaz.

Bazı cihazlar yüzde değil basamak verir, örneğin soundcore'da 0–5. Bu durumda `stepped.rs` basamak içinde zamana göre bir tahmin yürütür.

## 2. Üretici sürücüleri nasıl çalışır

Oyun çevre birimlerinin "sürücüsü" çoğunlukla bir Windows çekirdek sürücüsü değildir. Cihaz standart HID sınıfıyla, Windows'un kendi sürücüsüyle çalışır. Üreticinin yazılımı da ayrıca üreticiye özel bir HID koleksiyonu açar ve oradan komut gönderir. Bu koleksiyon genelde kullanım sayfası `0xFF00`–`0xFFFF` olan bir vendor sayfasıdır.

Üç tür yazılım var:

- **Masaüstü uygulaması:** Logitech G HUB, Razer Synapse, SteelSeries GG, Corsair iCUE, HyperX NGENUITY.
  - Arka planda bir servis çalışır, cihazı sürekli yoklar ve pil bildirimini kendisi gösterir.
  - Battery Hub'ın gönderdiği sorgular bu uygulamaların ve açık kaynak araçların (Solaar, OpenRazer, HeadsetControl) gönderdiği **okuma** sorgularıdır.
- **Web sürücüsü (WebHID):** ATK V HUB (hub.atk.pro), VXE, Scyrox, Aula, Finalmouse ve birçok Çin markası.
  - Chrome, Edge veya Opera, kullanıcının seçtiği HID cihazına doğrudan rapor gönderir; bilgisayara bir şey kurulmaz.
  - Battery Hub'ın Aula protokolü, Aula'nın kendi WebHID yapılandırıcısının konuştuğu protokoldür.
- **Telefon uygulaması:** soundcore, JBL, Sony, Bose, Shokz, JLab, Skullcandy.
  - Bluetooth üzerinden, üreticiye özel bir RFCOMM veya GATT servisiyle konuşur.

## 3. Ayarlar nasıl yazılır ve nereye kaydedilir

Ayarın gittiği iki yer var. Kullanıcının ayarın kalıcı olup olmadığını anlaması bu ikisinin farkına bağlı.

- **Cihazın kendi belleği (onboard):** Ayar farenin içindeki profile yazılır. Fare başka bir bilgisayara takılınca da geçerlidir. Web sürücülü markaların çoğu, değişikliği anında cihazın belleğine yazar (örnek: Scyrox).
- **Ana bilgisayar modu (host mode):** Ayar yalnızca yazılım çalışırken geçerlidir. Cihaz kapanıp açılınca veya alıcı yeniden takılınca kaybolur; yazılımın yeniden uygulaması gerekir. Logitech'in HID++ host modu böyledir.

Battery Hub'ın ayar yazdığı yerler (kodda olan):

| Marka | Ne yazılır | Nasıl | Kalıcılık |
|---|---|---|---|
| Logitech (`logitech_config.rs`) | DPI: `0x2202` Extended Adjustable DPI veya eski farelerde `0x2201`. Yoklama hızı: `0x8061` (8 kHz'e kadar indeksler) veya `0x8060` (milisaniye) | HID++ 2.0, büyük-endian değerler | Fare onboard profildeyse (`0x8100`, mod 1) host yazımı tutmaz. Battery Hub önce host moduna (2) geçirir, değerleri kendisi hatırlar ve yeniden uygular |
| Razer (`razer_config.rs`) | DPI ve yoklama hızı | OpenRazer protokolü: 90 baytlık feature raporu, işlem kimliği, komut sınıfı ve kimliği, en çok 80 argüman baytı, XOR sağlama toplamı | Fare önce eşleşen GET'e başarılı cevap vermeli. Razer donanımında denenmediği için ayar "doğrulanmadı" olarak gösterilir |
| RongYuan çipli fareler: Ajazz AJ159 APEX ve aynı çipi kullanan markalar (`ajazz_config.rs`) | Seçenek yazımları `0x53`, `0x54` | 64 baytlık feature raporu, `0xFFFF`/2 koleksiyonu. "Bit7" sağlama: bayt 0–6 toplanır, `0xFF - toplam` bayt 7'ye yazılır. Alıcı üzerinden: `0xF7` ile durum, `[0xF6, 5]` ile fare seçimi, kare, `0xF7` ile cevap bekleme, `0xFC` ile bırakma | Firmware'in sıfırlama, flash silme ve önyükleyici komutları da var; bu modül bunları üretemez. Yazım, cihazın kendi cevabından kurulur |

Oyun profilleri (`game_profile/`): bir oyun açılınca farenin önceki ayarları kaydedilir, oyunun ayarı yazılır, oyun kapanınca eskisi geri yüklenir. Program kapanırken de geri yüklenir.

## 4. Kodda olan markalar

### Logitech (VID `0x046D`)

- **Fare ve klavye (`logitech.rs`):** HID++ 2.0.
  - Doğru yüzde UnifiedBattery (`0x1004`) fonksiyon 1'den gelir; uzun rapor koleksiyonunda, usage 2.
  - Eski cihazlar: `0x1000` Battery Status, `0x1001` Battery Voltage (eğriyle yüzdeye çevrilir).
  - Alıcı (Lightspeed `0xC54D` vb.) ve doğrudan HID++ arayüzü (örn. `0xC0A8`) ayrı ayrı denenir.
  - HID++ hata baytlarını yüzde sanmak eskiden sahte %13 veriyordu, düzeltildi.
- **Kulaklıklar (`logitech_headset.rs`):**

  | Model | Pil verisi |
  |---|---|
  | G533/G535/G633–G935/G733/G PRO (X) | Hücre voltajı, model başına deşarj eğrisi |
  | G735 | UnifiedBattery (G HUB'ın verisi `unifiedBattery`, `useRealSoc`) |
  | G930 | Tek vendor feature raporu |
  | PRO X 2 LIGHTSPEED | "Centurion" kareleri, alıcının arkasındaki kulaklığa köprü |
  | G522 ve ASTRO A50 (gen 5) | Sabit vendor kareleri |

- **Sürücü:** G HUB. Ayarlar ya cihazdaki onboard profillere ya host moduna yazılır.

### Razer (VID `0x1532`)

- **BlackShark V2 HyperSpeed (`razer.rs`):** HyperSpeed alıcısı üzerinden vendor HID.
  - 64 baytlık rapor, ID `0x02`, kanal `0x60`, sınıf `0x80`.
  - Komutlar: `0x21` pil, `0x2A` şarj, `0x20` bağlantı.
  - Bayt 62 XOR sağlama toplamı.
  - Cevaplar yalnızca `0xFF14` vendor sayfasında gelir.
- **Kulaklık ayarları (`razer_headset.rs`):** Synapse 4'ün `AudioMxicDevice` protokolü, aynı çerçeve. Okuma `cmd`, yazma çoğunlukla `cmd | 0x80`. Durum `0x02` tamam, `0x05` desteklenmiyor; uygulama her ayarı sorar, yalnızca cevaplananları gösterir.
  - `0x1E/0x9E` donanım EQ açık, `0x13/0x93` EQ ön ayarı (0 varsayılan, 7 oyun, 8 müzik, 9 film, 250–254 e-spor, 255 özel).
  - `0x15/0x95` özel EQ'nun 10 bandı. Yazarken 0..10 (5 düz), okurken −5..5 dB. Yazma yalnızca özel ön ayar seçiliyken kabul edilir (cihazda ölçüldü).
  - `0x18/0x98` sidetone, `0x19/0x99` sidetone seviyesi 0..15, `0x2C/0xAC` otomatik kapanma (dakika, 0 kapalı), `0x27/0xA7` rahatsız etme.
  - `0x12/0x92` ANC (0 kapalı, 1..10, 255 ortam), `0x55/0xE9` mikrofon sessiz, `0x56/0xD6` mikrofon hassasiyeti (kapalı/düşük/yüksek), `0x16/0x96` mikrofon ön ayarı.
  - `0x66/0xE6` dongle ışığı; sınıf baytı `0x00` (alıcının kendi komutu).
  - BlackShark V2 HyperSpeed: EQ, sidetone, otomatik kapanma, rahatsız etme, mikrofon sessiz ve dongle ışığı destekli; ANC, mikrofon hassasiyeti/ön ayarı ve e-spor ön ayarları desteklenmiyor.
  - Synapse açıkken donanım EQ'sunu kapatıp THX'i yazılımda çalıştırır.
- **Fareler:** Ayarlar OpenRazer protokolüyle yazılır (yukarıdaki tablo). Fare pili henüz bu yoldan okunmuyor; OpenRazer pil için sınıf `0x07`, komut `0x80` kullanır (aday).
- **Sürücü:** Razer Synapse. Ayarlar onboard belleğe veya Synapse profiline yazılır.

### SteelSeries (VID `0x1038`, `steelseries.rs`)

- Model model, yalnızca o modelin kendi sorgusu, kendi arayüzünde.
- Örnek sorgular:
  - Arctis 1: `06 12`
  - Arctis 7: `06 18`
  - Arctis 9: `00 20`
  - Arctis 7+, Nova 3P/5, GameBuds: `00 B0`, 128 baytlık durum
  - Nova Pro Wireless: `06 B0`
  - Arctis Pro Wireless: `41 AA` ve `40 AA`
- **Sürücü:** SteelSeries GG.

### Corsair (VID `0x1B1C`, `corsair.rs`)

- Void / HS ailesi, Virtuoso XT ve SE, yeni alıcılar (Void Wireless V2, Virtuoso MAX, HS80 MAX).
- Yalnızca pil sorguları.
- **Sürücü:** iCUE.

### HyperX (HP `0x03F0` ve Kingston `0x0951`, `hyperx.rs`)

- Kablosuz kulaklıklar, yalnızca pil sorguları.
- **Sürücü:** NGENUITY.

### Ajazz, RongYuan çipi (VID `0x3151`, `ajazz.rs`)

1. `0xFFFF`/`0x02` koleksiyonu açılır (MI_02).
2. `SET_FEATURE [00 F7 …]` 2.4 GHz telemetrisini uyandırır.
3. 50–80 ms beklenir.
4. `GET_FEATURE 0x05` → `05 00 00 NN 01 LL …`. `NN` yüzde, `LL` farenin bağlantıda olup olmadığı.

Aynı çip birçok markada var. Ayarlar ve kalıcılık için yukarıdaki RongYuan satırına bak.

### Aula / Compx klavyeler (VID `0x3554`, `aula.rs`)

- Hiçbir koleksiyonda pil alanı yok. Pil, istek/cevap karesindedir:
  - Gönder: rapor `0x13`, 19 bayt: `[4A 00 00 … crc]`
  - Cevap: rapor `0x13`: `[4A paket indeks uzunluk yüzde durum … crc]`
- `crc`: rapor kimliği artı önceki tüm baytların toplamının düşük baytı.
- Doğrulandı: F75 alıcısı (`3554:FA09`): `4A 00 … 5D` → `4A 01 00 02 50 01 … B1`, yani %80.
- Yanlış bir istek Aula alıcısını susturabildiği için otomatik öğrenme bu markaya dokunmaz.
- **Sürücü:** Aula web yapılandırıcısı (WebHID).

### soundcore (`soundcore.rs`, `soundcore_rfcomm.rs`)

- Telefon uygulamasının kullandığı vendor RFCOMM servisi. Windows'un oluşturduğu COM portu genel SPP'dir ve bu protokolü taşımaz; vendor servis UUID'siyle bulunup doğrudan açılır.
- Kare: `08 EE 00 00 00 | kategori | komut | uzunluk (u16 LE) | veri | toplamsal sağlama`. Cevap `09 FF …`.
- `01:03` pil seviyeleri, `01:04` şarj bayrakları.
- Seviyeler basamaktır: çoğu modelde 0–5, bazılarında 0–10. `0xFF` bağlı olmayan kulaklık teki demektir.
- Yedek: Windows'un Bluetooth pil özelliği.

### Tek iki modelli markalar (`headsets.rs`)

- Sony INZONE, Audeze Maxwell, Lenovo, MCHOSE, Poly (Plantronics).
- `known.rs` motoru, HeadsetControl'ün topladığı bayt düzenleri yeniden yazılarak (kod kopyalanmadan).
- Donanımda denenmedi; çözülemeyen cevap "okuma yok" sayılır, asla seviye değil.

## 5. Aday markalar

Bu markalar ürün resmi kataloğuna eklendi ama pilleri henüz okunmuyor. Değerlendirme, ürünlerin bağlantı türüne ve kullandıkları yaygın çip ailelerine dayanır.

### 2.4 GHz oyun fareleri ve klavyeleri: Redragon, Fantech, Attack Shark, ATK, VXE, Scyrox, Ninjutso, Finalmouse, Epomaker, Darmoshark

- **Bağlantı:** Kendi 2.4 GHz alıcısı, Bluetooth ve kablo (üç mod).
- **Çip:** Çoğu, Ajazz gibi Çinli çip ailelerini kullanır: RongYuan (`0x3151`), Compx (`0x3554`), Beken, Instant, PixArt referans tasarımları.
- **Pil:** Alıcının vendor koleksiyonunda, sorgu–cevap şeklinde bir feature raporu.
  - USB kimliği RongYuan veya Compx olanlar büyük olasılıkla bugünkü `ajazz.rs` veya `aula.rs` karesine cevap verir.
  - Diğerleri için otomatik öğrenme (altı saatlik izleme) ilk yoldur.
- **Bluetooth modu:** Pil çoğunlukla BLE Battery Service (`0x180F`) ile gelir; Battery Hub bunu bugün de okur.
- **Sürücü:** Web sürücüsü (ATK V HUB / VXE, Scyrox, Finalmouse). Ayarlar değiştirildiği anda cihazın belleğine yazılır (Scyrox için doğrulanmış).
- **Sonraki adım:** Her marka için bir cihaz raporu (`report.rs`) toplanmalı. USB kimliği bilinen bir çipe denk gelirse mevcut okuyucuya eklenir.

### Klavyeler: Keychron, Lofree, Ducky, Epomaker

- **Keychron:** QMK/VIA ve yeni modellerde ZMK firmware'i.
  - Pil seviyesi standart bir HID alanında yayımlanmıyor; Linux kullanıcıları da göremediğini bildiriyor.
  - Bluetooth modunda BLE Battery Service okunabilir.
  - 2.4 GHz alıcıda Keychron Launcher'ın raw HID komut seti incelenmeli. Ayarlar Launcher ile klavyenin belleğine yazılır; firmware güncelleme ve programlama kablolu modda yapılır.
- **Lofree, Ducky:** Bluetooth modunda BLE Battery Service. 2.4 GHz alıcılar vendor koleksiyonu; otomatik öğrenmeye bırakılır.

### Bluetooth kulaklık ve hoparlörler: JLab, Skullcandy, Shokz, SoundPEATS, Edifier, Sennheiser, Marshall, JBL, Sony, Bose

- **Klasik Bluetooth (HFP):** Kulaklık pilini `AT+IPHONEACCEV` (Apple'ın komutu, birçok üretici kullanıyor) veya HFP Battery Level göstergesiyle bildirir. Windows bunu cihazın pil özelliğine yazar; Battery Hub `windows_battery.rs` ile okur. Microsoft'un aksesuar kılavuzu ses aksesuarlarından Battery Level göstergesini istiyor.
- **BLE ile de görünenler:** `0x180F` Battery Service. Windows değişiklikleri kendiliğinden yoklamaz; Battery Hub okur.
- **Sorunlu olanlar:** Bazı modeller (örnek: Bose QC35) pili yalnızca üreticiye özel servisle verir. Bunlar için soundcore'daki gibi telefon uygulamasının RFCOMM/GATT protokolü çözülmeli.
- **Ayarlar:** EQ, ANC gibi ayarlar telefon uygulamasıyla cihazın belleğine yazılır. Bilgisayardan ayar yazmak bu belgenin kapsamı dışında.

## 6. Bu PC'deki üretici yazılımlarından çıkarılanlar (Aralık 2026)

Razer kulaklık ayarlarında kullanılan yöntem (üreticinin kendi yazılımının dosyalarını okumak, sonra bağlı cihazda yalnızca okuma sorgusuyla doğrulamak) bu PC'deki diğer yazılımlara uygulandı.

**Kurulu olanlar:**

- Logitech G HUB `2026.8.1032159`
- Razer Synapse `4.0.896`

**Kurulu olmayanlar:** SteelSeries GG (kurulum dosyası indirilip açıldı, aşağıda), Corsair iCUE, HyperX NGENUITY, Ajazz ve Aula sürücüleri, soundcore. Chrome ve Brave'in service worker önbelleklerinde Ajazz/Aula WebHID yapılandırıcısı da yok. Bu markalar için yeni bilgi çıkarılamadı. Aşağıdaki "Kurulu olmayan markalar" bölümü yalnızca açık kaynaktan bilinenleri özetler.

**Bağlı cihazlar:**

| Cihaz | USB kimliği | Kodda |
|---|---|---|
| Logitech PRO X 2 SUPERSTRIKE, LIGHTSPEED alıcısı | `046D:C54D`, fare `40BD`, kabloda `C0A8` | Evet |
| Razer BlackShark V2 HyperSpeed | `1532:0565` | Evet |
| Ajazz AJ159 APEX | `3151:5007` | Evet |

### Logitech G HUB

**Nerede ne var:**

| Yer | İçerik |
|---|---|
| `C:\Program Files\LGHUB\lghub_agent.exe` | Cihazla konuşan arka plan ajanı (C++, ~100 MB). HID++ özellik sınıflarının adları RTTI string'lerinde açık okunuyor (`Feature2202ExtendedAdjustableDPI` gibi) |
| `C:\Program Files\LGHUB\resources\app.asar` | Electron arayüzü. Cihaza doğrudan dokunmaz, ajanla konuşur |
| `C:\ProgramData\LGHUB\depots\894860\core\data\devices\*.json` | Model tanımları: `modelId`, arayüz kimlikleri (`046d_c094` gibi), `capabilities`. 79 dosyanın 66'sı şifreli (`!!` başlıklı, `key-id`); 88 model düz JSON |
| `C:\ProgramData\LGHUB\depots\894860\<uuid>\` | Bağlı cihazın paketi: `default_configurations.json`, `defaults_override.json` (fabrika DPI tablosu, yoklama hızı, analog ön ayarları), `metadata.json` (resim, tuş konumları, CID'ler), `battery\battery.xml` (güç modeli) |
| `C:\Program Files\LGHUB\data\*eq_presets.json` | Kulaklık EQ ön ayarları |
| `%LOCALAPPDATA%\LGHUB\settings.db` | SQLite. `data` tablosunda tek satır, tüm ayarlar tek bir JSON blob |

**Taşıma:** HID++ 2.0. Alıcının vendor koleksiyonu `0xFF00`.

- Kısa rapor `0x10`: 7 bayt.
- Uzun rapor `0x11`: 20 bayt, `[11, cihaz, özellik indeksi, fonksiyon<<4 | swid, parametreler…]`.
- Hata cevabı: özellik indeksi `0xFF`.
- Sağlama toplamı yok.
- Özellik indeksi cihazdan sorulur: root `0x0000` fn0 `getFeature(id)`.
- Yeni kulaklıklar (PRO X 2 LIGHTSPEED, G522, ASTRO A50 gen 5) **Centurion** adlı ikinci bir protokolle konuşur. Kendi root'u (`0x0000 CenturionRoot`) ve özellik kümesi (`0x0001`) vardır. `0x0003 CentPPBridge` alıcıdan kulaklığa köprüdür. Bu protokol `logitech_headset.rs`'de pil için zaten var.

**Doğrulama:** Bağlı farede root `getFeature(0x0001)` ve FeatureSet `getCount` / `getFeatureID` ile özellik tablosu okundu. Yalnızca okuma yapıldı, ayar yazılmadı. Alıcının 1. yuvasında 35 özellik var, gizli/mühendislik olanlar hariç:

| İndeks | Özellik | Anlamı | Battery Hub'da |
|---|---|---|---|
| `0x01` | `0x0001` FeatureSet | Özellik listesi | Kullanılıyor |
| `0x02` | `0x0003` FirmwareInfo | Firmware sürümü | Kullanılıyor |
| `0x03` | `0x0005` DeviceNameType | Model adı | — |
| `0x04` | `0x1D4B` WirelessStatus | Yeniden bağlanma olayı | Yok |
| `0x05` | `0x0020` ConfigChange | Yapılandırma değişti çerezi | Yok |
| `0x06` | `0x1004` UnifiedBattery v5 | Pil | Kullanılıyor |
| `0x07`, `0x08` | `0x2250` AnalysisMode, `0x2251` | Sensör analiz modu | Yok |
| `0x09` | `0x2202` ExtendedAdjustableDPI | DPI | Kullanılıyor |
| `0x0A` | `0x8090` ModeStatus v3 | Mod durumu | Yok |
| `0x0B` | `0x80E0` BunnyHopping | Tuş tekrarı/zıplama | Yok |
| `0x0C` | `0x1B0C` AnalogButtons v1 | Analog tuşlar (HITS) | Kullanılıyor |
| `0x0D` | `0x8061` ExtendedAdjustableReportRate | Yoklama hızı | Kullanılıyor |
| `0x0E` | `0x8100` OnboardProfiles | Onboard/host modu | Kullanılıyor |
| `0x0F` | `0x8110` MouseButtonSpy | Tuş olaylarını yakalama | Yok |
| `0x10` | `0x1500` ForcePairing | Eşleştirme | Yok (yazma) |
| `0x21` | `0x1602` | Kimlik doğrulama | Yok |

**Ayarlar nereye kaydediliyor:**

- **G HUB profilleri (host modu):** `settings.db` içindeki JSON'da `cards` dizisi. Her kart bir ayar kümesidir: `MOUSE_SETTINGS_ADVANCED`, `MOUSE_SENSITIVITY`, `ANALOG_PRESET`, `ANALOG_CONFIGURATION`, `BUNNY_HOPPING`, `EQUALIZER`, `PRO_EQUALIZER`, `CENTURION_EQUALIZER`.
  - Bu PC'deki özel DPI kartı: `reportRate.value` 1000 (kablo) ve `wirelessRate` 4000 ayrı tutuluyor. Bu, `0x8061`'in bağlantı başına ayrı hız tutmasıyla uyumlu.
  - `advancedDpiTable` beş kademeli; her kademe `dpiX`/`dpiY` ve `lod` (kaldırma mesafesi) taşıyor.
  - Analog ön ayar kartı tuş başına değer tutar (CID `80` sol, `81` sağ): `actuationPointValues`, `rapidTriggerValues`, `clickHapticsValues`.
- **Cihaz:** G HUB onboard moddaysa `0x8100` ile profili cihaza yazar. Değilse ajan çalıştığı sürece host modunda uygular.
  - `devices/<model>/persistent_data.onboardMode` bu PC'de boş, yani fare G HUB'ın host modunda.
  - Battery Hub da yazmadan önce host moduna geçer (bkz. bölüm 3).
- **Pil:** G HUB son yüzdeyi ve uyarı düzeyini de saklar: `battery/<slot>/percentage`, `battery/<slot>/warning`, düzeyler `GREAT` vb.

**Güç modeli (`battery.xml`):** G HUB kalan süreyi bir güç modeliyle tahmin ediyor. PRO X 2 SUPERSTRIKE için:

- Pil kapasitesi 1.06 Wh, nominal 3.8 V.
- Her bloğun milivat cinsinden tüketimi yazılı:
  - Sensör: 500 Hz'de 1.867, 8 kHz'de 10.156
  - MCU (nRF52): 1 kHz'de 2.853, 8 kHz'de 6.111
  - Analog tuşlar: 1 kHz'de 0.608, üstünde 1.216
  - Haptik: seviye 1–5 için 0.116–0.821
  - Kablosuz yoklama aralığı: 8 ms'de 1.753, 0.125 ms'de 36.393

Bu tablo, kullanıcının seçtiği yoklama hızına ve haptik seviyesine göre "kalan saat" hesabı için doğrudan kullanılabilir. Dosya yalnızca G HUB'ın indirdiği cihazlar için var.

**Ajanda tanımlı, kodda olmayan özellikler (aday):** Ajan, her özellik için metot adlarını taşıyor. Metot adları RTTI'den okundu. **Fonksiyon numaraları string'lerde yok**; bunlar ya Solaar gibi açık kaynaktan alınmalı ya da tersine mühendislikle doğrulanmalı.

- **Fare ve klavye (HID++ 2.0):**
  - `0x80E0` BunnyHopping: G HUB varsayılanı `{enabled: true, timeout: 100}`.
  - `0x8090` ModeStatus.
  - `0x2250` AnalysisMode.
  - `0x2110`/`0x2111` SmartShift, `0x2121` HiResWheel: MX serisi.
  - `0x1814` ChangeHost, `0x1815` HostsInfos: çok cihazlı klavye/fare.
  - `0x8070`/`0x8071` RGB efektleri, `0x8080`/`0x8081` tuş başına ışık, `0x1981`/`0x1982`/`0x1983` klavye arka ışığı.
  - `0x40A0`–`0x40A3` Fn tersine çevirme, `0x4521`/`0x4522` tuş kapatma (Game Mode).
  - `0x1B08` AnalogKeys: klavyede rapid trigger, `getRapidTriggerState`/`setRapidTriggerState`.
  - `0x8103` GlobalDeviceSettings: güç kapatma ve güç tasarrufu zaman aşımı, ekran parlaklığı (`PowerOffTimeoutCapability`, `PowerSavingTimeoutCapability`). Okuma `readGlobalDeviceSettingsTag`, yazma `writeGlobalDeviceSettingsTag`.
- **Eski kulaklıklar (HID++ 2.0, G533–G935, G733):**
  - `0x8300` Sidetone
  - `0x8310` Equalizer: 10 bant, `eq_presets.json`
  - `0x8305` BassTone
  - `0x8320` JackDetection
  - `0x8330`–`0x8370` mikrofon ayarları
  - G733 tanımında `powerOffTimer: true` ve `audio.hasEq: true`.
- **Centurion kulaklıklar:**

  | Özellik | Metotlar |
  |---|---|
  | `0x0604` HeadsetAudioSidetone | `getSidetoneLevel`, `getSidetoneLevelSettings`, `setSidetoneLevel` |
  | `0x0605` HeadsetAudioANC | `getANCMode`, `setANCMode`, `get/setANCButtonCustomization` |
  | `0x020D` AdvancedParaEQ | `getEQInfos`, `getActiveEQ`, `setActiveEQ`, `getCustomEQ`, `setCustomEQ`, `getEQDefaults`. 5 bant, `centurion_eq_presets.json` |
  | `0x0636` OnboardEQ | `getEQInfos`, `getEQParameters`, `setEQParameters` |
  | `0x0108` AutoSleep | `getSleepTimer`, `setSleepTimer`, `getSleepState` |
  | `0x0601` HeadsetMicMute | `getMicMuteState`, `setMicMuteState`, `get/setMicLedSupport` |
  | `0x0611` HeadsetMicGain | `getInfo`, `getMicGain`, `setMicGain` |
  | `0x060B` HeadsetTones | `getToneEnabledState`, `setToneEnabledState`, sonification kümeleri |
  | `0x0618` HeadsetBatterySaverMode | `getEcoModeState`, `setEcoModeState` |
  | `0x0631` DoNotDisturb | `getDoNotDisturbState`, `setDoNotDisturbState` |
  | `0x0110` LEDBrightness | `getLEDBrightness`, `setLEDBrightness` |
  | `0x0104` BatterySOC | `getBatteryStatus`, `getVoltageInfo`. Pil için kodda var |

**Işık için ikinci yol:** G HUB `driver_logi_lamparray` sürücüsünü kuruyor. Alıcı Windows'ta `LAMPARRAY` alt cihazları olarak görünüyor (`USB\VID_046D&PID_C54D&LAMPARRAY\…_SLOT00`–`06`). Yani Logitech ışığı, üreticiye özel komut gerekmeden Windows'un Dynamic Lighting API'siyle (`Windows.Devices.Lights.LampArray`) okunup yazılabilir.

### Razer Synapse 4

- Synapse yalnızca bağlı cihazın modülünü indiriyor. Bu PC'nin önbelleğinde yalnızca kulaklığın `AudioMxicDevice` modülü var.
  - Önbellek: `%LOCALAPPDATA%\Razer\RazerAppEngine\User Data\Default\Service Worker\CacheStorage`, 284 MB, 5003 dosya.
  - Fare ve klavye protokolü yok, çünkü Razer fare bağlı değil.
- Kulaklık bölümü (bölüm 4, Razer) güncel; yeni bir şey çıkmadı.
- Fare ayarları için kaynak yine OpenRazer.
- Razer fare bağlandığında aynı önbellekte fare modülü aranmalı. Hedef: pil sınıfı `0x07` komut `0x80`, uyku zamanlayıcısı, düşük pil eşiği.

### Ajazz, Aula, soundcore

- **Ajazz, Aula:** PC'de sürücü yok. Bölüm 4'teki protokoller, cihazların kendi cevaplarından ve web yapılandırıcısından çıkarılmıştı; değişiklik yok.
- **soundcore:** Yalnızca telefon uygulaması var; protokol bölüm 4'te. EQ ve ışık gibi ayarlar telefon uygulamasının RFCOMM komutlarıdır. Bilgisayarda üreticinin kaynağı olmadığı için bu yöntemle çıkarılamaz. Açık kaynak kaynak: OpenSCQ30 projesi, ama o kulaklıkları kapsar; Select 4 Go gibi hoparlörler için ayrıca doğrulanmalı.

### SteelSeries GG (indirilen kurulum, çalıştırılmadı)

`SteelSeriesGG125.0.0Setup.exe` (438 MB, engine.steelseriescdn.com) 7-Zip ile açıldı. Kurulum çalıştırılmadı.

| Yer | İçerik |
|---|---|
| `apps\engine\SteelSeriesEngine.exe` | Cihazla konuşan motor (Go, 17 MB). `crypto/aes`, `aes.CTR`, `decryptionKey` string'leri var |
| `apps\engine\deviceSpecifications\*.edevice` | 489 model tanımı: 130 Arctis/Nova kulaklık, 106 fare, 56 Apex klavye. Kablosuz modellerde alıcı ve cihaz ayrı dosya (`_rx`, `_tx`). Her dosya `-----BEGIN DESCRIPTOR-----` arasında base64. Çözülünce yüksek entropili, yani şifreli. **Komut baytları bu dosyalarda.** Şifre çözülmedi: üreticinin şifrelemesini aşmak bu çalışmanın kapsamı dışında |
| `apps\engine\firmware\<sayı>\version.json` | Firmware paketleri. Klasör adı `VID << 16 \| PID` ondalık sayısıdır: `272109860` = `1038:1124` |
| `SteelSeries.GG.DeviceIO.dll` | .NET, yalnızca genel HID/SetupAPI taşıması; cihaza özel komut yok |
| `apps\engine\driver\` | Windows sürücü kurulumu (DIFx) |

Motorun string'lerinden çıkan, kodda işe yarayacak bilgiler:

- **Pil üç biçimde bildiriliyor:**
  - `SingleBatteryStatus`: tek pil.
  - `PrimaryAndBackupBatteryStatus`: Arctis Nova Pro Wireless'ın değiştirilebilir iki pili, takılı ve yedek.
  - `LeftRightCaseBatteryStatus`: GameBuds, iki kulak ve kutu.
  
  Battery Hub'ın Nova Pro ve GameBuds okuyucuları bu üç durumu ayrı ayrı göstermeli.
- **Ayarlar:** ChatMix (`SetDeviceChatMixStatus`, `GetCurrentChatMixValuesForDevice`), ekolayzer (`equalizer_data`), DPI (`xdpi`/`ydpi`), yoklama hızı profilleri, "Smart DPI" (oyuna göre DPI).
- **Sonuç:** Komut baytları için kaynak yine HeadsetControl'dür. GG'nin dosyalarından okunabilen tek açık veri model listesi ve USB kimlikleridir.

### Logitech G HUB kurulum dosyası

`lghub_installer.exe` (71 MB, download01.logi.com) tek bir önyükleyici. Cihaz tanımları kurulumdan sonra depolardan iniyor. Kurulu G HUB'da bulunandan fazlası yok.

### İndirilemeyenler

- **Corsair iCUE:** Yalnızca küçük bir çevrimiçi yükleyici var; modüller ancak yükleyici çalışınca iniyor. Çalıştırılmadı.
- **HyperX NGENUITY:** Yalnızca Microsoft Store'da; açılabilecek bir kurulum dosyası yok.

### Kurulu olmayan markalar (yazılımdan doğrulanmadı)

Bu üç marka için kaynak HeadsetControl'dür. Bayt düzenleri oradan, model model alınmalı.

| Marka | Okunabilen ayarlar (HeadsetControl'e göre) | Kalıcılık |
|---|---|---|
| SteelSeries Arctis / Nova (GG) | Sidetone, otomatik kapanma (dakika), EQ ön ayarı ve özel EQ, mikrofon LED parlaklığı, mikrofon sesi | Bazı modellerde ayrı bir "kaydet" komutu gerekir; modele göre doğrulanmalı |
| Corsair Void / HS (iCUE) | Sidetone, ışık açık/kapalı. iCUE ayarları kendi profilinde tutar | Yazılım çalışırken |
| HyperX Cloud (NGENUITY) | Çoğu modelde yalnızca pil; bazılarında otomatik kapanma | Modele göre |

Bu yazılımlar PC'ye kurulursa aynı yöntem uygulanmalı: kurulum klasöründeki JS/JSON dosyaları ve ajanın string'leri okunmalı.

### Battery Hub'a eklenebilecekler, öncelik sırasıyla

1. **Logitech kalan süre tahmini (`battery.xml`):** Yalnızca dosya okuma, cihaza dokunmaz. G HUB'ın güç modeli ve kullanıcının yoklama hızı ile haptik seviyesinden "kalan saat" hesaplanır. Bu PC'deki fare için hazır. Modeli olmayan cihazda gösterilmez.
2. **Centurion kulaklık ayarları (PRO X 2 LIGHTSPEED, G522, A50 gen 5):** Sidetone (`0x0604`), otomatik uyku (`0x0108`), mikrofon sessiz (`0x0601`), EQ (`0x020D`, 5 bant). Çerçeve kodda var, bu yüzden Razer kulaklık ekranına en çok benzeyen iş bu. Önce fonksiyon numaraları bir cihazda okuma ile doğrulanmalı.
3. **HID++ eski kulaklıklar (G733 vb.):** Sidetone (`0x8300`), 10 bant EQ (`0x8310`), güç kapatma zamanlayıcısı. Kulaklık yolu kodda var.
4. **Logitech `0x8103` GlobalDeviceSettings:** Yeni farelerde ve kulaklıklarda güç kapatma ve güç tasarrufu zaman aşımı. Tag tabanlı okuma/yazma; biçim çözülmeli.
5. **Logitech `0x80E0` BunnyHopping:** Bu PC'deki farede var. G HUB'da tek anahtar ve zaman aşımı. Protokol çözülmeli.
6. **Işık:** Önce Windows Dynamic Lighting (LampArray); bu, üreticiden bağımsız standart yoldur. Logitech `0x8070`/`0x8071` ancak ondan sonra.
7. **Razer fare pili ve uyku zamanlayıcısı:** Bir Razer fare bağlanınca Synapse önbelleğinden doğrulanmalı.
8. **SteelSeries / Corsair / HyperX ayarları:** Donanım ve yazılım olmadan HeadsetControl'e göre yazılabilir, ama doğrulanmadan "doğrulanmadı" olarak gösterilmeli.

## 7. Güvenlik kuralları (kodda uygulanan)

- Yalnızca bilinen bir modele, o modelin kendi arayüzünde, kendi sorgusu gönderilir. Tanımadığı cihaza bir şey gönderilmez.
- Pil için yalnızca okuma sorguları gönderilir.
- Ayar yazımı, cihaz önce eşleşen okuma isteğine doğru cevap verdikten sonra yapılır. Yazılan değer cihazın kendi cevabından kurulur.
- Çözülemeyen cevap "okuma yok" sayılır.
- Otomatik öğrenme cihaza hiçbir şey yazmaz.

## Kaynaklar

- [HeadsetControl](https://github.com/Sapd/HeadsetControl): kulaklık pil sorgularının açık kaynak kaynağı; [geliştirme notları](https://github.com/Sapd/HeadsetControl/wiki/Development)
- [LGSTrayBattery](https://github.com/vortex852456/LGSTrayBattery): Logitech HID++ pil okuma (Solaar'a dayanır)
- [Bluetooth SIG Battery Service v1.1](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/BAS_v1.1/out/en/index-en.html)
- [Microsoft: Bluetooth klasik ses aksesuarı kılavuzu](https://learn.microsoft.com/en-us/windows-hardware/design/accessory-guidelines/bluetooth-accessory-guidelines/bluetooth-accessory-guidelines-classic-audio)
- [bluetooth_classic_battery_windows](https://github.com/SpartanX1/bluetooth_classic_battery_windows): HFP `AT+IPHONEACCEV` ile pil
- [BleBatterySubscribe](https://github.com/joelspadin/BleBatterySubscribe): Windows'ta BLE pil bildirimlerine abone olma
- [Apple bluetooth-dev: AT+XAPL ve AT+IPHONEACCEV](https://lists.apple.com/archives/bluetooth-dev/2016/Feb/msg00001.html)
- [WebHID spesifikasyonu](https://wicg.github.io/webhid), [Chrome: WebHID](https://developer.chrome.com/docs/capabilities/hid?hl=en)
- [ATK V HUB web sürümü](https://www.atk.store/blogs/news/atk-v-hub-web-version-instructions)
- [TechPowerUp: Scyrox V8 yazılımı](https://techpowerup.com/review/scyrox-v8/7.html): ayarların anında onboard belleğe yazılması
- [Keychron Launcher](https://www.keychron.com/blogs/news/keychron-launcher-review), [Keychron QMK](https://github.com/CalcProgrammer1/keychron_qmk)
- [Linux çekirdeği: pil raporlayan fareler yoklanmalı](https://lkml.iu.edu/hypermail/linux/kernel/1804.0/01465.html)
- [Solaar HID++ özellik listesi](https://github.com/pwr-Solaar/Solaar/blob/master/lib/logitech_receiver/hidpp20_constants.py)
- [OpenSCQ30](https://github.com/Oppzippy/OpenSCQ30): soundcore kulaklık protokolü
- [Windows Dynamic Lighting / LampArray](https://learn.microsoft.com/en-us/uwp/api/windows.devices.lights.lamparray)
- [Peripheral Instinct (WWW'25)](https://misc0110.net/web/files/peripheralinstinct_www25.pdf): WebHID ile klavye/fare yeniden programlama riski

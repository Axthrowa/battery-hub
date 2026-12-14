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

## 6. Güvenlik kuralları (kodda uygulanan)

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
- [Peripheral Instinct (WWW'25)](https://misc0110.net/web/files/peripheralinstinct_www25.pdf): WebHID ile klavye/fare yeniden programlama riski

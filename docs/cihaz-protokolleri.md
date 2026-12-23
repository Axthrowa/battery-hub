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
| Üretici uygulamasının yerel API'si (yedek) | G HUB veya iCUE açıkken, Battery Hub'ın kendisi soramadığı cihazlar | `ghub.rs`: G HUB'ın `127.0.0.1:9010` WebSocket'i (alt protokol `json`), yalnızca `GET /devices/list` ve `GET /battery/<id>/state`. `icue.rs`: iCUE SDK v4 `CDPI_BatteryLevel`; DLL (`iCUESDK.x64_2019.dll`) paketle gelmez, kullanıcı exe'nin yanına koyarsa, dosya Corsair imzası taşıyorsa ve deneysel cihazlar açıksa yüklenir. İkisi de doğrudan okumanın altında sıralanır; aynı cihaz tek kart olur |
| İmzalı sorgu kuralları (`device-queries.json`) | Yeni bir modelin pil sorgusu, uygulama sürümü beklemeden | `rules.rs` + `remote_queries.rs`: tek istek (output/feature), cevapta desen, seviye baytı ve aralığı, isteğe bağlı şarj ve kapalı baytı. Dosya kendi katalog anahtarıyla imzalı; `keys/catalog.pub` `UNSET` iken hiç okunmaz. Bilinmeyen alan ve düşük sürüm reddedilir. Yalnızca takılı ve özel okuyucusu olmayan cihazlara uygulanır. Kural, yazacağı arayüzün numarasını ya da bir vendor sayfasını (`0xFF00` ve üstü) belirtmek zorundadır; belirtmeyen kural yüklenmez, çünkü baytları cihazın standart fare ve klavye koleksiyonlarına da giderdi. Biçim: `RELEASE.md` |

Hiçbiri tutmazsa iki yedek yol var:

- **Bayt taraması:** Pil taşıması beklenen koleksiyonlarda yapılır (`hid_battery.rs`).
- **Otomatik öğrenme:** Bağlı ama okunamayan bir alıcının yalnızca kendi tanımladığı feature raporları altı saat boyunca izlenir. Pil gibi davranan tek bayt varsa yeri kaydedilir (`autolearn.rs`). Cihaza hiçbir şey yazılmaz.

Bazı cihazlar yüzde değil basamak verir, örneğin soundcore'da 0–5. Bu durumda `stepped.rs` basamak içinde zamana göre bir tahmin yürütür.

### Hangi üretici çerçevesi kime gider

Yanlış cihaza giden tek bir çerçeve o cihazı susturabilir. Bu yüzden her okuyucu, hedefini VID, PID, arayüz ve kullanım sayfasına bakarak seçer. `target.rs` içindeki bir test bu seçimi sabit bir cihaz listesiyle karşılaştırır.

| Okuyucu | Kime yazar |
|---|---|
| `ajazz.rs` | Yalnızca VID `0x3151`, yalnızca `0xFFFF`/2 koleksiyonu |
| `aula.rs` | VID `0x3554`, `0x258A`, `0x372E`, `0x1A2C`, `0x24AE`, `0x3696`; yalnızca `0xFF00` ve `0xFF02` sayfaları |
| `logitech.rs` | VID `0x046D`; `0xFF00` sayfasında usage 1 ve 2 ile daha yüksek vendor sayfaları. Önyükleyici kipindeki bilinen alıcı ve farelere (`AAAA`, `AAAC`, `AAAD`, `AAAE`, `AAE5`, `AAF8`, `AB07`) hiçbir şey gönderilmez |
| `razer.rs`, kulaklık çerçevesi | BlackShark V2 HyperSpeed (`0565`, `056E`) ve adı kulaklık olduğunu söyleyen Razer ürünleri |
| `razer.rs`, OpenRazer çerçevesi | İşlem kimliği bilinen modeller (bölüm 4, Razer); listede olmayanlar yalnızca deneysel destek açıkken; kulaklıklara hiçbir zaman |
| `known.rs` modelleri | Kayıttaki VID ve PID; kayıt arayüz ya da sayfa belirtiyorsa yalnızca orası |
| `hid_battery.rs`, Sony sorgusu | Yalnızca DualShock 4 (`05C4`, `09CC`, `0BA0`) ve DualSense (`0CE6`, `0DF2`) |

Ajazz okuyucusu eskiden `0x1A2C`, `0x093A` ve `0x18F8` VID'lerine de `0xF7` çerçevesi yazıyordu. Bunlar Ajazz'ın değil, birbiriyle ilgisiz klavye ve farelerin paylaştığı OEM kimlikleridir. Aynı çerçeve daha önce Compx tabanlı Aula alıcılarını kendi sorgularına cevap veremez hale getirmişti. `0x1A2C` bugün yalnızca Aula okuyucusunun listesindedir; o, kendi `0x13` raporunu gönderir. `0x093A` ve `0x18F8` için özel okuyucu kalmadı; bu cihazlar otomatik öğrenmeye ve imzalı kurallara açıktır.

Tablonun dışında kalan tek yol, kullanıcının başlattığı "Cihaz ekle" taramasıdır (`discover.rs`). Üretici çerçevesi göndermez; ama pilini kendisi bildirmeyen ve özel okuyucudan değer almayan her cihazın bütün arayüzlerinden 0–15 numaralı feature raporlarını ister.

### Cihaz başına tek konuşma (`lease.rs`)

Okuyucular yan yana çalışır, ayarlar da başka iş parçacıklarından yazılır. İkisi aynı cihazla aynı anda konuşursa birbirlerinin cevabını okur. Bu yüzden bir cihazı açan, işi bitene kadar sırayı elinde tutar.

- Sıra cihaz başınadır. Bir cihazın bütün arayüzleri ve koleksiyonları aynı sıradadır; aynı modelden iki cihaz da tek sırayı paylaşır. Farklı modeller birbirini bekletmez.
- Sıra geliş sırasına göre işler. Uygulanan bir ayar, süren okumanın bitmesini bekler.
- Bekleme en çok 8 saniyedir. Sonra ayar "cihaz meşgul" hatası verir. Razer, `known.rs` ve imzalı kural okuyucuları o turda cihazın öbür koleksiyonlarını da denemez; Aula ve Ajazz okuyucuları öbür arayüzleri dener ve her birinde yeniden bekleyebilir.
- Sıra yalnızca çalışan uygulamanın içindedir. `--json` ile açılan ikinci kopya, G HUB ve Synapse bu sırayı görmez.

### Cevap vermeyen cihazlar (`quiet.rs`)

Cihaz kapalıyken alıcısı takılı kalır ve sorgular boşa gider. Üst üste 3 sessiz turdan sonra cihaz daha az yorulur:

| Okuyucu | 3 sessiz turdan sonra |
|---|---|
| Razer kulaklık (`0565`, `056E`) | Her turda sorulur ama cevap sekizde bir süreyle (en az 60 ms) beklenir |
| Öbür Razer kulaklıkları | Cevap verse de vermese de en çok 5 dakikada bir sorulur, arada son değer gösterilir. Tek bir cevap kaybolursa son değer yine gösterilir; kapatılan kulaklık ikinci cevapsız soruya kadar, yaklaşık 10 dakika görünür. Saklanan değer son cevaptan en çok 20 dakika sonra silinir. BlackShark V3, birkaç saniyede bir sorulunca bağlantısını koparıyor (openrazer PR 2794) |
| Ajazz, Aula | Tur başına tek deneme (normalde 4 ve 3) |
| `known.rs` modelleri, OpenRazer, imzalı kurallar | En çok 30 saniyede bir sorulur |

`0565`, `056E`, Ajazz ve Aula için beş sessiz turdan biri yine tam süreyle sorulur; çünkü cihazın açılması Windows'ta bir olay üretmez ve uyanan cihaz kısa süreye yetişemeyebilir. Pencere kapalıyken tur aralığı en çok 60 saniyedir, yani geri gelen bir cihaz en geç 5 dakika kadar sonra tam süreyle sorulur.

Sayaç şu durumlarda sıfırlanır: cihaz cevap verince, pano yenilenince (Yenile düğmesi, panonun açılması ya da öne gelmesi) ve bilgisayara herhangi bir HID arayüzü takılıp çıkarılınca. Öbür Razer kulaklıklarının 5 dakikası bunların hiçbiriyle kısalmaz.

Sessizlik sayılmayanlar: açılamayan cihaz (meşgul ya da duraklatılmış), alıcının "cihaz kapalı" cevabı ve yalnızca dinlenen Sony INZONE Buds. Logitech'in yuva taraması ile soundcore kendi zamanlayıcılarını kullanır.

### G HUB firmware yüklerken

Firmware'i Battery Hub yazmaz, G HUB yazar. Araya giren bir çerçeve yüklemeyi bozabileceği için bu sırada Battery Hub hiçbir Logitech cihazını açmaz (`hid.rs`, `pause`). Tek cihaz yerine bütün üretici duraklatılır, çünkü cihaz da alıcısı da yükleme sırasında PID değiştirir.

- **Başlangıç:** Güncelleme Battery Hub'dan başlatılınca ya da cihaz ayarları penceresi, G HUB'ın `/dfu/info` cevabında `STATE_IN_PROGRESS` görünce. Battery Hub başlatmadan önce süren Logitech konuşmalarının bitmesini bekler; 8 saniyede bitmezse başlatmaz. G HUB bir engel bildiriyorsa (`startBlocker`) da başlatmaz.
- **Onay:** Battery Hub'dan başlatmadan önce bir Windows penceresi cihazı, yüklü ve yeni sürümü gösterip sorar (`firmware.rs`).
- **Bitiş:** Pencere, beklenen güncellemelerin sürdüğünü ve sonra bittiğini görünce. Pencere kapalıysa bunu gören olmaz; duraklama, güncellemenin başlatılmasından ya da son görülmesinden 10 dakika sonra kendiliğinden kalkar.
- **Kart:** G HUB'ın ya da Windows'un verdiği değer görünmeye devam edebilir. Bu değerden bildirim, şarj bitişi ya da bağlantı kopması sonucu çıkarılmaz.

Duraklama sırasında Logitech cihazlarına yine de ulaşabilenler:

- HID listesinin yenilenmesi: bunun için her arayüz kısaca açılır ve adı sorulur.
- Ayrı süreçte çalışan `--json` ve `--scan-devices`: duraklamayı bilmezler.
- Yeniden başlatılan uygulama: duraklama yalnızca bellekte tutulur.

G HUB'ın içinden başlatılan bir güncelleme de, o cihazın ayarlar penceresi açık değilse fark edilmez.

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
- **Ana bilgisayar modu (host mode):** Ayar yalnızca yazılım çalışırken geçerlidir. Cihaz kapanıp açılınca veya alıcı yeniden takılınca kaybolur; yazılımın yeniden uygulaması gerekir. Logitech'in HID++ host modu böyledir; fare, ayarlar penceresindeki "Farenin kendi profiline dön" düğmesiyle kendi profiline geri verilir.

Battery Hub'ın ayar yazdığı yerler (kodda olan):

| Marka | Ne yazılır | Nasıl | Kalıcılık |
|---|---|---|---|
| Logitech (`logitech_config.rs`) | DPI: `0x2202` Extended Adjustable DPI veya eski farelerde `0x2201`. Yoklama hızı: `0x8061` (8 kHz'e kadar indeksler) veya `0x8060` (milisaniye). Analog tuşlar: `0x1B0C` | HID++ 2.0, büyük-endian değerler | Fare onboard profildeyse (`0x8100`, mod 1) host yazımı tutmaz. Battery Hub, DPI ya da hız yazmadan önce fareyi host moduna (2) geçirir. Farenin onayladığı değerleri açık kaldığı sürece hatırlar ve fare yeniden bağlanınca yeniden uygular |
| Razer (`razer_config.rs`) | DPI ve yoklama hızı (125, 500, 1000 Hz) | OpenRazer protokolü: 90 baytlık feature raporu, işlem kimliği, komut sınıfı ve kimliği, en çok 80 argüman baytı, XOR sağlama toplamı | DPI farenin kalıcı değişken deposuna yazılır. Ayar yalnızca deneysel destek açıkken sunulur ve Razer faresinde denenmediği için "doğrulanmadı" olarak gösterilir |
| RongYuan çipli fareler: Ajazz AJ159 APEX ve aynı çipi kullanan markalar (`ajazz_config.rs`) | Seçenek yazımları `0x53`, `0x54` | 64 baytlık feature raporu, `0xFFFF`/2 koleksiyonu. "Bit7" sağlama: bayt 0–6 toplanır, `0xFF - toplam` bayt 7'ye yazılır. Alıcı üzerinden: `0xF7` ile durum, `[0xF6, 5]` ile fare seçimi, kare, `0xF7` ile cevap bekleme, `0xFC` ile bırakma | Farenin flash belleğine yazılır, kalıcıdır. Firmware'in sıfırlama, flash silme ve önyükleyici komutları da var; bu modül bunları üretemez. Yazım, cihazın kendi cevabından kurulur |

Oyun profilleri (`game_profile/`): bir oyun açılınca farenin önceki hızı kaydedilir ve oyunun ayarı yazılır; oyun ya da program kapanınca eskisi geri yüklenir. Yazmaya izin verilmeyen bir fareye (aşağıya bak) oyunun ayarı gönderilmez, önceki ayarı da kaydedilmez.

- **Yalnızca hızı değiştiren oyun:** DPI ve kademe ancak oyun DPI'yı da değiştirecekse kaydedilir. Yoksa oyun bitince yalnızca hız geri gelir ve DPI'ya dokunulmaz; ayarlarda bir masaüstü DPI'sı seçiliyse o yazılır.
- **Ajazz kademesi:** Oyunun DPI'sı, farenin son okunduğu kademeye yazılır; bekleyen bir kayıt varsa onun kademesine. Oyun bitince aynı kademeye kendi DPI'sı döner ve fare o kademeye geçer. Son okumadan sonra farenin düğmesiyle seçilen kademe bu yüzden DPI'sını yitirmez, ama yeniden seçilmesi gerekir. O kademe artık yoksa oyun sonunda yalnızca hız geri yüklenir.
- **Reddedilen geri yükleme:** Fare uyuyorsa ya da G HUB veya Synapse açıksa kayıt silinmez. Yeniden denendiği yerler: sonraki oyunun bitişi, programın kapanışı ve açılışı, oyun çalışmıyorken de oyun ayarlarının, salt okunur kipin ya da deneysel desteğin değişmesi ve yedek içe aktarma. Pencereyi açmak yeniden deneme başlatmaz.
- **Sonradan seçilen ayar:** Oyun çalışmıyorken bu uygulamadan seçilen ayar bekleyen kayıttan çıkar ve üstüne yazılmaz: hız seçilince hız; DPI ya da kademe seçilince ikisi birden; "Farenin kendi profiline dön" ile kaydın tamamı. G HUB'da, Synapse'te ya da farenin düğmesiyle yapılan seçim kaydı değiştirmez. Oyun sırasında seçilen ayar da değiştirmez; oyun bitince üstüne yazılır.

### Yazma izni (`write_gate.rs`)

Her ayar yazımından önce iki şeye bakılır. Biri tutarsa yazılmaz ve nedeni gösterilir:

1. **Salt okunur kip:** Ayarlar > Genel > Cihaz desteği altındaki "Cihaz ayarlarını değiştirme" seçeneği. Açıkken hiçbir cihaza ayar yazılmaz.
2. **Üreticinin uygulaması:** Logitech için `lghub_agent.exe` veya `lghub.exe`, Razer için `RazerAppEngine.exe` veya `Razer Synapse 3.exe` çalışıyorsa o markaya ayar yazılmaz. `lghub_updater.exe` sayılmaz; o, G HUB kapalıyken de çalışan bir servistir. Windows süreç listesini vermezse yazmaya izin verilir.

Denetim; fare ve Razer kulaklık ayarlarını, oyun profillerini, oyun sonrası geri yüklemeyi ve Logitech ayarının kendiliğinden yeniden uygulanmasını kapsar. Yeniden uygulama reddedilirse hatırlanan değer de silinir; yoksa G HUB kapanınca orada yapılan seçimin üstüne yazılırdı. Pil sorguları etkilenmez. Firmware güncellemesini başlatmak salt okunur kipte de mümkündür, çünkü firmware'i G HUB yazar ve kullanıcı ayrıca onaylar. Corsair cihazlarına ayar yazılmadığı için iCUE'ye bakılmaz.

## 4. Kodda olan markalar

### Logitech (VID `0x046D`)

- **Fare ve klavye (`logitech.rs`):** HID++ 2.0.
  - Doğru yüzde UnifiedBattery (`0x1004`) fonksiyon 1'den gelir; uzun rapor koleksiyonunda, usage 2.
  - Eski cihazlar: `0x1000` Battery Status, ondan sonra HID++ 1.0 register `0x0D`. Bunlar yalnızca cihaz `0x1004`'ün olmadığını söylerse sorulur; cevapsız kalan bir sorgu "yok" sayılmaz. `0x1000`'de seviye 0 "bilinmiyor" demektir.
  - `0x1001` Battery Voltage farelerde kullanılmaz, çünkü yüzde değil milivolt verir.
  - Alıcı (Lightspeed `0xC54D` vb.) ve doğrudan HID++ arayüzü (örn. `0xC0A8`) ayrı ayrı denenir.
  - HID++ hata baytlarını yüzde sanmak eskiden sahte %13 veriyordu, düzeltildi.
- **Ayarlar (`logitech_config.rs`):** Bir özelliğin indeksi her cihazda farklıdır. Yanlış indekse giden çerçeve başka bir özelliğe yazar; bir farede okuma olan fonksiyon numarası ötekinde yazma olabilir.
  - İndeksler root'tan sorulur ve cihazın kendi özellik listesinden (`0x0001`) doğrulanır. Sonuç HID yolu ve yuva başına hatırlanır; PID yetmez, çünkü aynı model iki alıcı aynı PID'i taşır.
  - Hatırlanan indeksler her ayar okumasından ve yazımından önce root'a yeniden sorulur. Biri değişmişse hiçbir şey yazılmaz, o yuvada hatırlanan ayarlar bırakılır ve fare baştan öğrenilir. Cevap gelmemesi değişiklik sayılmaz, ama o sırada ayar da yazılmaz.
  - Takılı iki alıcı aynı modelse ayar değişikliği reddedilir; hangi fareye gideceği bilinemez.
  - Hatırlanan DPI ve hız, fare onları tutmuyorsa en çok dakikada bir yeniden yazılır. Alıcı başka bir USB girişine takılırsa yolu değişir ve yeni bir seçime kadar yeniden uygulanmaz.
  - DPI ve hız ayrı komutlarla yazılır, biri tutup öbürü tutmayabilir. Onaylanan değer hatırlanır, reddedilende önceki seçim kalır. Yazıma hiç cevap gelmezse o değer için hiçbir şey hatırlanmaz; fare onu almış olabilir. Yarım kalan değişiklikten sonra ayarlar sonraki turda fareden yeniden okunur.
  - "Farenin kendi profiline dön" düğmesi önce hatırlanan değerleri siler, sonra `0x8100` ile fareyi onboard moduna (1) alır.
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
  - Önce bağlantı ve pil sorulur. Seviye gelmezse uyandırma raporu (ID `0x05`) gönderilir ve aynı sorgular 40 ms sonra bir kez daha sorulur; cevap veren kulaklığa uyandırma gitmez. Şarj durumu yalnızca seviye gelince sorulur.
- **Kulaklık ayarları (`razer_headset.rs`):** Synapse 4'ün `AudioMxicDevice` protokolü, aynı çerçeve. Okuma `cmd`, yazma çoğunlukla `cmd | 0x80`. Durum `0x02` tamam, `0x05` desteklenmiyor; uygulama her ayarı sorar, yalnızca cevaplananları gösterir.
  - `0x1E/0x9E` donanım EQ açık, `0x13/0x93` EQ ön ayarı (0 varsayılan, 7 oyun, 8 müzik, 9 film, 250–254 e-spor, 255 özel).
  - `0x15/0x95` özel EQ'nun 10 bandı. Yazarken 0..10 (5 düz), okurken −5..5 dB. Yazma yalnızca özel ön ayar seçiliyken kabul edilir (cihazda ölçüldü).
  - `0x18/0x98` sidetone, `0x19/0x99` sidetone seviyesi 0..15, `0x2C/0xAC` otomatik kapanma (dakika, 0 kapalı), `0x27/0xA7` rahatsız etme.
  - `0x12/0x92` ANC (0 kapalı, 1..10, 255 ortam), `0x55` mikrofon sessiz (yalnızca okunur; BlackShark V2 HyperSpeed yazma komutu `0xE9`'u reddediyor), `0x56/0xD6` mikrofon hassasiyeti (kapalı/düşük/yüksek), `0x16/0x96` mikrofon ön ayarı.
  - `0x66/0xE6` dongle ışığı; sınıf baytı `0x00` (alıcının kendi komutu).
  - BlackShark V2 HyperSpeed: EQ, sidetone, otomatik kapanma, rahatsız etme ve dongle ışığı okunup yazılır; mikrofon sessiz yalnızca okunur; ANC, mikrofon hassasiyeti/ön ayarı ve e-spor ön ayarları desteklenmiyor.
  - Synapse açıkken donanım EQ'sunu kapatıp THX'i yazılımda çalıştırır.
  - İlk yazımdan önce: ürün `0565`, `056E`, adı kulaklık olduğunu söyleyen ya da telefon kullanım sayfası (`0x000B`) bulunan bağlı bir Razer ürünü olmalı; kulaklık ayar sorgularına cevap vermeli; değişecek her değer aralığında olmalı (otomatik kapanma 0–60 dakika, dongle ışığı 0 veya 255). Bir değer bile aralık dışındaysa hiçbiri yazılmaz.
  - Kulaklığın sunmadığı ya da zaten tuttuğu değer gönderilmez. Sonda bütün ayarlar yeniden okunur ve pencere kulaklığın tuttuğunu gösterir.
- **Fareler ve klavyeler, pil (`razer.rs`):** OpenRazer protokolü, sınıf `0x07`, komut `0x80`; seviye 0–255 aralığında gelir ve yüzdeye çevrilir. Şarj durumu komut `0x84` ile sorulur. OpenRazer'ın kaynağından yazıldı, Razer faresinde ya da klavyesinde denenmedi.
  - Her modelin firmware'i belli bir işlem kimliğine cevap verir. Uygulamanın listesi (PID'ler onaltılık):

    | İşlem kimliği | Modeller |
    |---|---|
    | `0x3F` | `0059`, `005A`, `0072`, `0073`, `007C`, `007D`, `025A` |
    | `0xFF` | `001F`, `0024`, `0025`, `0032`, `003E`, `003F`, `0044`, `0045`, `007A`, `007B`, `0083` |
    | `0x9F` | `025C`, `0271`, `02BA`, `0290`, `0296`, `02D5`, `02D2` |
    | `0x1F` | `008F`, `0090`, `0088`, `0086`, `006F`, `0070`, `0062`, `0094`, `0095`, `00E0`, `0077`, `0080`, `009C`, `00A6`, `00A5`, `009E`, `009F`, `00DB`, `00DA`, `00B0`, `00AF`, `00B7`, `00B6`, `00C3`, `00C2`, `00C4`, `00C5`, `00B3`, `00AA`, `00AB`, `00CB`, `00CC`, `00CD`, `00D6`, `00D7`, `009A`, `00A7`, `00A8`, `00B4`, `00B8`, `00B9`, `00D4`, `00D3`, `00BE`, `00BF`, `00E5`, `00E6`, `00C0`, `00C1`, `00DE`, `00DF`, `00C8`, `00C7`, `00D0`, `00D1`, `0258`, `02B9`, `02CD`, `0292`, `0298`, `02D7`, `02D4` |

  - Listedeki modellerin pili deneysel destek kapalıyken de sorulur. Listede olmayan bir model yalnızca "Deneysel cihaz desteği" açıkken, `0x1F` ile sorulur.
  - Cevap 100 ms, yavaş dört modelde (`0062`, `0094`, `0095`, `00E0`) 450 ms beklenir. Süre dolduğunda hâlâ "meşgul" diyen ama seviye taşıyan cevap pil için kabul edilir, ayarlar için edilmez.
- **Fare ayarları (`razer_config.rs`):** Yalnızca deneysel destek açıkken.
  - İşlem kimliği pilinkiyle aynıdır. Tek istisna Lancehead Wireless'tır (`006F`, `0070`): pil `0x1F`, ayarlar `0x3F`.
  - Fare önce DPI sorgusuna, aynı komutu taşıyan başarılı bir cevap vermelidir; vermeyene yazılmaz.
  - DPI tavanı 16.000'dir. Fare program açıldığından beri daha yüksek bir DPI gösterdiyse tavan o değerdir.
  - Yazılan değer geri okunur ve istenenle karşılaştırılır. Tutmazsa 0,8 saniye sonra bir kez daha okunur; yine tutmazsa hata, farenin hangi değerde kaldığını söyler.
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

Pil, VID `0x3151` taşıyan ve `0xFFFF`/2 koleksiyonu olan her cihaza sorulur; PID'e bakılmaz, çünkü aynı çip birçok markada var.

1. `0xFFFF`/`0x02` koleksiyonu açılır (MI_02).
2. `SET_FEATURE [00 F7 …]` 2.4 GHz telemetrisini uyandırır.
3. 50–80 ms beklenir.
4. `GET_FEATURE 0x05` → `05 00 00 NN 01 LL …`. `NN` yüzde, `LL` farenin bağlantıda olup olmadığı.

Ayar çerçeveleri için bölüm 3'teki RongYuan satırına bak. Ayar yazımı flash belleğe bütün bir blok yazar; bloğun içinde aydınlatma, uyku ve tuşlar da vardır. Bu yüzden (`ajazz_config.rs`):

- Ayar yalnızca üç PID'e yazılır: `5007`, `5008` ve `4026` (AJ159 APEX; DPI en çok 42.000, hız alıcıda 8000 Hz'e, kabloda 1000 Hz'e kadar). `5008` alıcısı elde olmadı; sınırlarının aynı ailedeki `5007` ile aynı olduğu varsayılıyor, doğrulanmadı. Başka modellerin ayarları gösterilir, değiştirilmez.
- Blok, fare üst üste iki kez aynı cevabı vermeden yazılmaz; en çok üç kez sorulur. Yalnızca geri yazılacak baytlar karşılaştırılır.
- Alıcı üzerinden sorarken iki okumanın arasında öteki blok da sorulur (`0xD3` hız, `0xD4` DPI). Aktarma düşerse alıcı bir önceki cevabı geri verir; arada başka bir soru olmasa o cevap kendi kendini doğrulardı.
- Değişecek bütün bloklar, ilki yazılmadan önce okunur. İmkânsız bir profil, hız ya da DPI kademe tablosu gelirse hiçbir şey yazılmaz.
- Fare istenen değeri zaten tutuyorsa yazma çerçevesi gönderilmez.
- Önce DPI, sonra hız yazılır; hız değişince fare alıcısına yeniden bağlanır.
- Sonuç geri okunur ve istenenle karşılaştırılır. İstenen değer iki okumada da görünmezse hata, hangi ayarın tutmadığını söyler.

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
| Logitech PRO X2 SUPERSTRIKE, LIGHTSPEED alıcısı | `046D:C54D`, fare `40BD`, kabloda `C0A8` | Evet |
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

**Güç modeli (`battery.xml`):** G HUB kalan süreyi bir güç modeliyle tahmin ediyor. PRO X2 SUPERSTRIKE için:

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
7. **Razer fare uyku zamanlayıcısı:** Bir Razer fare bağlanınca Synapse önbelleğinden doğrulanmalı. Fare pili artık okunuyor (bölüm 4), o da aynı yolla doğrulanmalı.
8. **SteelSeries / Corsair / HyperX ayarları:** Donanım ve yazılım olmadan HeadsetControl'e göre yazılabilir, ama doğrulanmadan "doğrulanmadı" olarak gösterilmeli.

## 7. Güvenlik kuralları (kodda uygulanan)

- Üretici çerçevesi yalnızca okuyucusunun tanıdığı hedefe, o hedefin kendi koleksiyonunda gönderilir (bölüm 1'deki tablo). İmzalı kural da hedefini belirtmek zorundadır.
- Bir cihazla aynı anda tek konuşma yapılır.
- Pil için yalnızca okuma sorguları gönderilir. Cevap vermeyen cihaz daha seyrek ya da daha kısa sorulur.
- Ayar yazımı, cihaz önce eşleşen okuma isteğine doğru cevap verdikten sonra yapılır. Aralık dışı değer gönderilmez.
- Salt okunur kipte ve üreticinin uygulaması (G HUB, Synapse) çalışırken o cihazlara ayar yazılmaz.
- G HUB firmware yüklerken Logitech cihazları açılmaz.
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

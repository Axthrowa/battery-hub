# Battery Hub 0.7 — Güvenlik, cihaz güvenliği, cihaz kapsamı ve temalar: geliştirme planı

Tarih: 2026-12-20 · Taban: 0.6.2 (`7b0d48d`) · Durum: Faz 1 kodda bitti, donanımda denenmedi; öbür fazlar taslak, onay bekliyor

## 1. Amaç

Dört iş kolu, tek plan:

1. **Güvenlik açıkları** kapatılacak.
2. **Cihazı bozabilecek ya da yanlış ayarlayabilecek hatalar** kapatılacak.
3. Uygulama **olabildiğince çok cihazın pilini** okuyacak.
4. **Yeni arayüz stilleri, renk temaları ve kullanıcının kendi renk paleti** eklenecek.

Bulgular 0.6.2 kodunun okunmasından geliyor. Hiçbir şey donanımda denenmedi; "doğrulandı" kod okumasıyla doğrulandı demektir, "olası" ise gerçek cihazda görülmedi demektir.

### Gerçekçi sınırlar

- **"Tüm cihazlar" garanti edilemez.** Bazı markalar pili yalnızca şifreli ya da kapalı bir protokolle verir (Bose, JBL, Samsung, Sennheiser, SteelSeries GG tanımları). Bunlarda tek kaynak Windows'un kendi gösterdiği değerdir. Hedef: pili *herhangi bir açık yoldan* okunabilen her cihazı okumak, okunamayanı da dürüstçe "pil verisi yok" diye göstermek.
- **Okumak için cihaza yazmak gerekir.** Çoğu satıcı protokolü soru-cevap biçimindedir. Yanlış cihaza giden tek bir çerçeve o cihazı susturabilir ([hid.rs:156-160](../src-tauri/src/devices/hid.rs) bunu yaşanmış bir olay olarak anlatıyor). Bu yüzden kapsam genişletmesi, güvenlik işleri bitmeden başlamaz.
- **Firmware yazan kod yok.** Uygulama firmware'i kendi yazmıyor; G HUB'a ya da satıcının uygulamasına devrediyor. Kalıcı "tuğla" riski bulunmadı. Riskler: susan alıcı, yanlış kalıcı ayar, flash aşınması, pil tüketimi.

## 2. Bugünkü durum

Sağlam bulunan ve korunacak parçalar:

| Alan | Durum |
|---|---|
| WebView | CSP katı, `freezePrototype` açık, pencere başına ayrı yetki dosyası, `dangerouslySetInnerHTML` yok |
| Yerel API | Yalnızca `127.0.0.1`, Host/Origin/Sec-Fetch-Site denetimi, yalnızca GET, sabit zamanlı token karşılaştırma |
| Sırlar | Yedisi de Credential Manager'da; WebView yazabilir, okuyamaz; yedek dışa aktarımı içermez |
| Güncelleme | İmzalı, https, `requireSignedVersion` |
| Uzak katalog / kurallar | İmza ayrıştırmadan önce, `deny_unknown_fields`, boyut ve kayıt sınırı |
| Resimler | Yalnızca https, 1.5 MB sınır, sihirli bayt denetimi, yol kaçışı yok |
| CI | Her action SHA ile sabit, `cargo-deny`, CodeQL; koda gömülü Discord webhook'u yok (`build.rs:16` reddediyor) |
| Cihaz yazma korumaları | Kulaklıklarda VID+PID+arayüz+kullanım sayfası eşleşmesi, SET öncesi GET, `mouse::validate`, deneysel bayrağı, oyun profili geri alma günlüğü, ayrıştırıcı fuzz testleri |

## 3. Bulgular

Önem sırasıyla. D = kod okumasıyla doğrulandı, O = olası.

### 3.1 Cihaz güvenliği

| No | Önem | Bulgu | Yer | |
|---|---|---|---|---|
| C1 | Yüksek | Ajazz okuyucusu cihazı **yalnızca VID ile** eşliyor ve her adaya `F7` çerçevesi yazıyor. Listede genel OEM VID'leri var (`1A2C`, `093A`, `18F8`); `1A2C` aynı anda Aula listesinde. Aynı çerçeveler daha önce Aula alıcılarını susturmuştu. | `hid.rs:154-162`, `ajazz.rs:161-175,306-344`, `aula.rs:39` | D |
| C2 | Yüksek | Poll ile ayar yazımı arasında **cihaz başına kilit yok** (yalnızca Razer kulaklıkta var). 19 okuyucu paralel çalışıyor; Ajazz'ın çok çerçeveli "seç → flash'a yaz" dizisinin arasına poll çerçevesi girebilir. | `devices/poll.rs:56-82`, `ajazz_config.rs:105-127`, `razer.rs:65` | D / etkisi O |
| C3 | Yüksek | Logitech özellik indeksleri (PID, yuva) ile önbellekleniyor ve yalnızca HID yol kümesi değişince siliniyor. Poll, "istenen" DPI/hızı bu indekslerle 60 sn'de bir yeniden yazıyor. Aynı PID'li iki alıcı, yeniden eşlenen yuva ya da firmware güncellemesi SET'i başka özelliğe yollayabilir. | `logitech.rs:55-69,441-484,513-523` | D / etkisi O |
| C4 | Orta | Ajazz ayar yazımı tüm seçenek bloğunu (aydınlatma, uyku, tuşlar, DPI tablosu) yalnızca komut yankısı denetlenen bir yanıttan yeniden kuruyor ve **flash'a** yazıyor. Geri okuma var ama istekle karşılaştırılmıyor. Oyun profili her oyunda en az iki flash yazımı yapıyor. | `ajazz_config.rs:150-158,259-339`, `game_profile/worker.rs:210-259` | D |
| C5 | Orta | Logitech yazımı fareyi onboard'dan **host moduna** alıyor ve geri almıyor. Hiçbir yazma yolu G HUB / Synapse / iCUE'nin çalıştığını denetlemiyor. | `logitech_config.rs:393-416` | D |
| C6 | Orta | Bazı aralıklar cihazdan gelmiyor: Razer DPI varsayımı, bilinmeyen Ajazz PID'leri için 12000 varsayılanı, Razer kulaklıkta `auto_off` ve `dongle_light` denetimsiz. `set_razer_headset_settings` her PID'i kabul ediyor. | `razer_config.rs:43-44,110-119`, `ajazz_config.rs:210-224`, `razer_headset.rs:217-292`, `commands.rs:104-111` | D |
| C7 | Orta | OpenRazer sorgusu (`07/80`, sabit işlem kimliği `1F`) **her Razer arayüzüne** gidiyor ve deneysel bayrağın arkasında değil. | `razer.rs:185-232,290-309` | D |
| C8 | Orta | İmzalı uzak kural 1–64 bayt çıkış/feature raporunu VID+PID eşleşen cihaza her poll'da yollayabiliyor; arayüz ve kullanım sayfası isteğe bağlı, opcode listesi yok. Bugün yayınlanan dosyada kural yok. | `rules.rs:147-176,202-209` | D |
| C9 | Orta | DFU/bootloader farkındalığı yok. HID++ her `046D` PID'ine, Razer çerçeveleri her `1532` arayüzüne gidiyor; G HUB firmware yazarken poll sürüyor. `start_firmware_update` G HUB'ın `blocker` alanına bakmıyor. | `logitech.rs:108-147`, `ghub.rs:226-239` | O |
| C10 | Orta | Pil tüketimi: BLE'de her poll'da önbelleksiz GATT keşfi, Razer'da her poll'da uyandırma çerçevesi, Audeze'de poll başına 20 çerçeve. Geri çekilme (back-off) yalnızca dört okuyucuda var. | `ble_gatt.rs:57-150`, `razer.rs:157-160`, `headsets.rs:148-161` | O |
| C11 | Düşük | Değer hataları: DualShock 4 USB raporu yanlış dala giriyor (bayt 30 yerine 53 okunuyor); HID++ `0x1000` seviye 0 → %5; G930 yanıtı doğrulanmıyor. Sony `GET_FEATURE 0x01` her `054C` arayüzüne (kulaklıklar dahil) gidiyor. | `hid_battery.rs:160-189,341`, `logitech/hidpp.rs:172-183`, `logitech_headset.rs:134-147` | D |
| C12 | Düşük | Elle tarama her cihazın her arayüzüne `GET_FEATURE 0–15` gönderiyor. | `discover.rs:21-23,199-262` | D |

Kilitleme, hedef eşleştirme ve yazma dizileri için **hiç test yok**.

### 3.2 Güvenlik

Güvenlik bulguları düzeltilene kadar bu belgede yer almaz.

### 3.3 Cihaz kapsamı

Bugün okunanlar: Logitech fare/klavye (HID++), 15 Logitech kulaklık, Razer BlackShark V2 HyperSpeed, SteelSeries/Corsair/HyperX **kulaklıkları**, birkaç Sony INZONE/Audeze/Lenovo/Poly kulaklık, Ajazz, Aula/Compx, Soundcore; ayrıca standart HID pil alanı, BLE Pil Servisi, Windows'un Bluetooth pil özelliği, G HUB ve iCUE köprüleri.

| No | Boşluk | Yer |
|---|---|---|
| K1 | Xbox denetleyicileri: XInput/GameInput pil okuması hiç yok. | — |
| K2 | DualShock 4 hatalı (C11); DualSense Bluetooth raporu `0x31` yok; Switch Pro, Joy-Con, 8BitDo, GameSir yalnızca ad olarak tanınıyor. | `hid_battery.rs:160-189`, `brand.rs:115-117` |
| K3 | Logitech fareler `0x1001` BatteryVoltage'ı atlıyor; yalnızca voltaj veren Lightspeed fareler G HUB olmadan okunmuyor. README bunu desteklenir gösteriyor. | `logitech.rs:295` |
| K4 | BLE: yalnızca ilk pil servisi, şarj durumu yok, bildirim yok, yalnızca eşlenmiş cihazlar. | `ble_gatt.rs:56-114` |
| K5 | Kart modeli tek yüzde + tek şarj bayrağı. Sol/sağ kulaklık, kutu, ikinci pil gösterilemiyor; çözücüler iki değeri de görüyor ama düşüğünü alıyor. | `reading.rs:52-56`, `steelseries.rs:53-61` |
| K6 | `covered_by_a_reader` markanın **tüm VID'ini** sahipleniyor. Bir SteelSeries faresi ya da Compx olmayan bir Redragon ne öğrenilebiliyor ne de imzalı kural alabiliyor. | `hid.rs:229-235`, `autolearn.rs:314`, `rules.rs:248` |
| K7 | Öğrenme yalnızca *pasif okunabilen feature raporundaki tek baytı* buluyor. Input raporu, soru-cevap, voltaj, 16 bit ve çok pilli cihazlar öğrenilemiyor. Arka uçta `get_input_report` yok. | `autolearn.rs:27-47`, `hid_battery.rs:10-12` |
| K8 | İki topluluk kataloğu da boş. Paylaşım ve imza altyapısı hazır, içerik yok. | `catalog/device-locations.json`, `catalog/device-queries.json` |
| K9 | Aynı cihaz hem alıcıda hem Bluetooth'ta ise iki kart çıkıyor. Aynı adlı iki Logitech cihazı tek alıcıda birleşiyor. | `merge.rs:41-46`, `logitech.rs:658-660` |
| K10 | Razer fare/klavye, HyperSpeed çoklu alıcı; SteelSeries/Corsair/HyperX fare ve klavyeleri; Keychron, Glorious, Pulsar, Lamzu, ASUS ROG, Roccat, Turtle Beach, Xiaomi, Zowie, Dell, Surface, Wacom/XP-Pen: okuyucu yok. | `brand.rs:101-136` |
| K11 | AirPods/Beats (kulaklık başına ve kutu): BLE yayın dinleyicisi yok. | — |
| K12 | Dizüstü pili tek toplu kart; UPS bilerek süzülüyor; HID sayfa `0x84` ayrıştırılmıyor. | `windows_battery.rs:384-426`, `hid_battery.rs:191-198` |
| K13 | Testlerde soru-cevap dökümü (transcript) yeniden oynatma düzeneği yok; tek rapor fixture'ı var. | `devices/replay_tests.rs` |

Belge sapması: `docs/cihaz-protokolleri.md:99` OpenRazer sorgusunun uygulanmadığını söylüyor; uygulanmış (C7). Faz 1'de düzeltildi.

### 3.4 Temalar

Bugün: 11 arayüz stili (`data-ui`), 11 renk teması (`data-palette`), açık/koyu/sistem, yarı saydam paneller, 6 hazır vurgu rengi + serbest renk seçici, 4 zemin + kullanıcı resmi.

| No | Bulgu | Yer |
|---|---|---|
| T1 | **Kullanıcının kendi paleti yok.** Yalnızca vurgu rengi serbest. | `SettingsContext.tsx:222-228` |
| T2 | Kontrast denetimi elle yapılmış, test yok. Ölçüm: 6 açık temada `--ui-subtle` metni `ink-800` zemininde 4.40–4.45:1 (eşik 4.5); `ink-700` üzerinde 31 çift eşiğin altında (en kötü 3.67). `--ui-surface` ve `--ui-raised` üzerinde hepsi geçiyor. | `palettes.css` |
| T3 | Tema paylaşmanın tek yolu tam yedek dosyası. | `backup.rs` |
| T4 | Stil × tema × açık/koyu × saydam = 484 birleşim; görsel regresyon denetimi yok. | `interface-styles.css` |
| T5 | Mini HUD kendi tek rengini kullanıyor; temayı izlemiyor. "Saydam" paneller yalnızca CSS; gerçek Windows malzemesi (Mica/Acrylic) yok. | `hud.rs:44-49`, `tauri.conf.json` |

## 4. Yaklaşım

Üç sıralama düşünüldü:

1. **Önce güvenlik ve cihaz güvenliği, sonra kapsam, temalar paralel** (seçilen). Yeni okuyucu demek yeni yazma yolu demek; kilit, hedef eşleştirme ve test düzeneği olmadan eklenen her okuyucu C1 türünde yeni risk getirir. Temalar Rust tarafına neredeyse dokunmuyor, bu yüzden bağımsız yürür.
2. Önce kapsam. Kullanıcının en çok gördüğü kazanç bu, ama bilinen yüksek bulguların üstüne yeni yazma yolları ekler. Reddedildi.
3. Hepsi tek büyük sürümde. İnceleme ve geri alma zorlaşır; donanımda denenmemiş çok değişiklik aynı anda çıkar. Reddedildi.

Kapsam için ilke: **önce yazmayan yollar.** Sıra: Windows/XInput/BLE gibi işletim sisteminin verdiği değerler → pasif input raporu okuma → belgelenmiş, model düzeyinde eşlenen soru-cevap protokolleri → topluluk kuralları.

## 5. Fazlar

Her faz tek başına yayınlanabilir. Her fazın sonunda `npm run build`, Rust testleri, vitest ve `python -m unittest discover -s scripts -p "test_*.py"` geçmeli.

### Faz 1 — Cihaz güvenliği (0.7.0)

| İş | Kapsam | Bitti sayılır | Durum |
|---|---|---|---|
| 1.1 Hedef eşleştirme (C1, C7, C11) | Ajazz yazımı VID+PID+kullanım sayfası tablosuna bağlanır; `1A2C`, `093A`, `18F8` için kanıtlı PID yoksa yazma yok. OpenRazer sorgusu bilinen PID tablosuna ve o PID'in işlem kimliğine bağlanır; tablo dışı cihazlar deneysel bayrağın arkasına. Sony `GET_FEATURE` yalnızca oyun kolu PID'lerine. | "Kime yazılır" testi: sahte cihaz listesiyle her okuyucunun yazdığı VID/PID/arayüz kümesi sabit bir beklentiyle karşılaştırılır; yeni bir yazma hedefi testi kırar | Bitti, farklı |
| 1.2 Cihaz kilidi (C2) | HID yoluna göre tek kilit; poll, ayar yazımı ve oyun profili işçisi aynı kilidi alır. `razer.rs:65` kilidi buna taşınır. | İki iş parçacıklı test: çok çerçeveli yazma dizisinin arasına poll çerçevesi girmiyor | Bitti, farklı |
| 1.3 Logitech indeks güvenliği (C3) | Önbellek anahtarına HID yolu eklenir; her SET öncesi indeksin beklenen özellik kimliğini gösterdiği tek istekle doğrulanır. | Kaydırılmış özellik tablosu veren sahte cihazda SET gönderilmiyor | Bitti, genişledi |
| 1.4 Ajazz yazımı (C4) | Yanıt uzunluğu ve içeriği denetlenmeden blok yeniden kurulmaz; değer değişmediyse flash'a yazılmaz; geri okuma istekle karşılaştırılır, uyuşmazlık hata olarak döner. Bilinmeyen PID'de 12000 varsayılanı yerine yazma reddedilir. | Bozuk yanıtla yazma yapılmıyor; aynı değerle ikinci çağrı çerçeve göndermiyor | Bitti, genişledi |
| 1.5 Satıcı uygulaması ve host modu (C5, C9) | Yazmadan önce G HUB / Synapse / iCUE süreci aranır; çalışıyorsa yazma yapılmaz ve kartta nedeni yazar. "İstenen" ayar silinince fare onboard moduna geri alınır. G HUB firmware yazarken o cihazın poll'u durur; `blocker` doluysa güncelleme başlatılmaz. | Süreç listesi taklit edilerek test edilir | Bitti, farklı |
| 1.6 Aralıklar (C6) | Razer DPI/hız PID tablosundan; Razer kulaklık alanları aralık denetimli; `set_razer_headset_settings` yalnızca bilinen PID'leri kabul eder. | Aralık dışı her değer için ret testi | Bitti, farklı |
| 1.7 Kural kısıtı (C8) | Kural, arayüz ya da satıcı kullanım sayfası (`≥ 0xFF00`) belirtmek zorunda; belirtmeyen kural yüklenmez. | `Rule::validate` testi | Bitti |
| 1.8 Poll maliyeti (C10) | Dört okuyucudaki geri çekilme tek ortak yardımcıya alınır ve hepsine uygulanır. Razer uyandırma çerçevesi yalnızca yanıt gelmeyince. BLE keşfi önbelleklenir (Faz 3.4 ile birlikte). | Yanıt vermeyen sahte cihaza giden çerçeve sayısı zamanla düşüyor | Kısmen bitti |
| 1.9 Değer hataları (C11) | DS4 dalı düzeltilir, HID++ `0x1000` eşlemesi düzeltilir, G930 sıfır yanıtı reddedilir. | Her biri için çözücü testi | Bitti |
| 1.10 Salt okunur kip | Ayarlar > Genel: "Cihaz ayarlarını değiştirme". Açıkken hiçbir ayar yazımı ve oyun profili uygulanmaz. | Açıkken `set_mouse_setting` hata döner | Bitti |

**Durum (2026-12-20).** Aşağıdakilerin hepsi yazıldı ve sahte cihazlarla sınandı. **Bu fazda yapılan hiçbir şey gerçek donanımda denenmedi.** Yayından önce aşağıdaki denemeler yapılmalı. Davranışın ayrıntısı `docs/cihaz-protokolleri.md` içinde.

#### Plandan farklı yapılanlar

- **1.1:** Ajazz'ın pil sorgusu PID tablosuna değil, VID `3151` ile `FFFF`/2 koleksiyonuna bağlandı; tablo, aynı çipi kullanan ve bugün okunan başka markaları karttan silerdi. PID tablosu yalnızca ayar yazımında var (`5007`, `5008`, `4026`). `1A2C` Aula okuyucusunda kaldı; Ajazz çerçevesi artık gitmiyor. OpenRazer sorgusu kulaklıklara deneysel destek açıkken de gitmez.
- **1.2:** Kilidin anahtarı HID yolunun kendisi değil, yoldaki cihaz kimliği. Böylece bir cihazın bütün arayüzleri tek sırada bekler; aynı modelden iki cihaz da sırayı paylaşır. Bekleyenler geliş sırasıyla alınır, 8 saniye sonra "meşgul" hatası döner.
- **1.3:** İndeks yalnızca yazmadan değil, ayar okumadan önce de doğrulanır; yanlış özellikte okuma numarası bir yazma olabilir. Aynı model iki alıcı takılıysa ayar değişikliği reddedilir.
- **1.4:** Bir blok ancak fare iki kez aynı cevabı verirse yazılır. Alıcı üzerinden, iki okumanın arasında öteki blok da sorulur; yoksa alıcının eski cevabı kendini doğrulayabilirdi.
- **1.5:** Ret nedeni kartta değil ayarlar penceresinde görünür; oyun profilinde günlüğe yazılır. Onboard moduna dönüş kendiliğinden değil, fare ayarlarındaki "Farenin kendi profiline dön" düğmesiyle olur; kendiliğinden dönüş her yeniden başlatmada DPI'yı değiştirirdi. iCUE aranmaz, çünkü Corsair'e ayar yazan kod yok. Firmware sırasında tek cihaz değil bütün Logitech cihazları duraklar, çünkü PID'ler yükleme sırasında değişir. Güncelleme başlamadan önce süren konuşmaların bitmesi beklenir.
- **1.6:** Razer DPI tavanı PID tablosundan gelmez; OpenRazer'da böyle bir tablo yok. Tavan, 16.000 ile farenin program açıldığından beri gösterdiği en yüksek DPI'dan büyük olanı. Kulaklık ayarı sabit bir PID listesine değil, adıyla ya da telefon kullanım sayfasıyla kulaklık olduğu anlaşılan bağlı Razer ürünlerine açık.
- **1.8:** Ortak yardımcı Aula, Ajazz, Razer, `known.rs` modelleri ve imzalı kurallarda kullanılıyor. Logitech'in yuva taraması ve soundcore kendi zamanlayıcılarında kaldı; onlar cevapsız poll saymıyor, süreyle çalışıyor. Geri çekilen Razer kulaklık, Ajazz ve Aula beş sessiz poll'da bir yine tam süreyle sorulur. BLE keşif önbelleği yapılmadı, 3.4'te.
- **1.10:** Kip yalnızca ayar yazımını kapatır. G HUB'a firmware yükletmek açık kalır, çünkü kullanıcı bunu ayrıca onaylar.

#### Bırakılanlar ve ertelenenler

Kullanıcıyı etkileyenler:

1. **Karar gerekiyor:** Oyun bitince farenin eski hızı geri yazılır; oyun DPI'yı da değiştirdiyse eski DPI da. Kullanıcı önceden "Farenin kendi profiline dön" demişse yalnızca hız yazılsa bile fare yeniden host moduna geçer.
2. Logitech'te seçilen değerler alıcının USB girişine bağlıdır. Alıcı başka girişe takılırsa yeni bir seçime kadar yeniden uygulanmaz.
3. G HUB iki okuma arasında (bir dakikaya kadar; fare cevap vermiyorsa daha uzun) açılıp kapatılırsa fark edilmez ve orada yapılan ayarın üstüne eski seçim yazılır.
4. Firmware duraklamasını erken bitiren tek yer cihaz ayarları penceresi; kapalıysa 10 dakika beklenir. Arka planda izleme, G HUB'ın gerçek bir güncellemede bildirdiği durumlar görülünce yapılmalı (aşağıda 13. deneme).
5. `--json`, `--scan-devices` ve yeniden başlatılan uygulama duraklamayı bilmez. Çözüm: açılışta G HUB'a `/dfu/info` sormak.
6. Razer farenin gösterdiği en yüksek DPI yalnızca bellekte. Program, DPI'yı değiştiren bir oyun sırasında çökerse ve farenin eski DPI'sı 16.000'in üstündeyse, sonraki açılışta geri yükleme hızla birlikte bütünüyle reddedilir.
7. Reddedilmiş bir oyun geri yüklemesi saklanır ve sonra yeniden denenir. Oyun çalışmıyorken Battery Hub'dan seçilen ayar kayıttan çıkar, üstüne yazılmaz. G HUB'da, Synapse'te, farenin düğmesiyle ya da oyun sırasında yapılan seçim ise kayıttan yeni olsa da eskisiyle değişebilir. Kayıt model ve yuvayla tutulduğu için aynı modelden başka bir fareye de gidebilir.
8. Kapalı bir cihaz pencere kapalıyken açılırsa kartı 5 dakika kadar gecikebilir. Kapalı bir Razer kulaklık takılıyken `--json` 5–6 saniye sürer.
9. Oyun göstergesi, yazma reddedilen farede de kuralın hızını gösterir. Reddetme nedenleri her dilde İngilizce çıkar.
10. Oyun sırasında seçilen ayar oyun bitince eskisiyle değişir: hız her zaman, DPI ise oyun DPI'yı değiştirdiyse ya da bir masaüstü DPI'sı seçiliyse.
11. Reddedilmiş bir geri yükleme beklerken Ajazz farede başka bir kademeye DPI seçilirse bekleyen DPI bırakılır. Oyunun yazdığı kademede oyunun DPI'sı kalır; ayarlar penceresinde görünür ve elle düzeltilir.
12. Bir farenin ayarları geri yüklenirken başka bir fareye ayar uygulamak ya da programdan çıkmak birkaç saniye bekleyebilir.
13. Oyun sırasında programdan çıkılınca iki fareden biri cevap vermezse oyunun ayarında kalır; geri yükleme sonraki açılışta yeniden denenir. Çıkış tam oyun başlarken, ayarlar farelere yazılırken olursa bir fareye oyunun ayarı geri yüklemeden sonra yazılabilir. O zaman kayıt da silinmiştir ve sonraki açılış düzeltmez; ayar elle geri verilir.

Sonraki fazları ilgilendirenler:

1. **Elle tarama (C12)** hiçbir fazın işi değil ve açık: her arayüze hâlâ `GET_FEATURE 0–15` gidiyor.
2. **3.3 için:** Özellik sorusunu HID++ hatasıyla geri çeviren eski Logitech cihazlarında sıra HID++ 1.0 pil okumasına gelmiyor.
3. **3.8 ve 4.2 için:** Kilit ve geri çekilme VID ve PID ile çalışır. Aynı modelden iki alıcıdan birinin cevabı ikisini de "cevap veriyor" sayar.
4. **Ajazz `5008` alıcısı** elde yok. `5007` ile aynı koleksiyonu ve sınırları kullandığı varsayıldı.

#### Donanımda denenecekler

Sıra önemli: önce yalnızca okuyanlar, sonra ayar yazanlar, en sonda da isteğe bağlı firmware adımı.

Başlamadan önce:

- "Yalnızca okur" denen denemeler hiçbir ayarı değiştirmez, ama cihaza sorgu çerçevesi gönderir. Razer kulaklığa bir de telsizden uyandırma çerçevesi (`0x05`) gider.
- 1–6. denemelerde Ayarlar > Genel > "Cihaz ayarlarını değiştirme" açık olsun; uygulama o sırada kendiliğinden de bir şey yazmaz. 7–12. denemeler için kapat. Önceki bir oyundan kalmış geri yükleme varsa kip kapanınca hemen yazılır; değerleri bundan sonra not et.
- Oyun profillerini kapalı tut; yoksa bir oyunun açılıp kapanması fareye ayar yazar. Yalnızca 9. ve 10. denemede açılır, her birinin sonunda yeniden kapatılır.
- Fare denemelerinde elinin altında ikinci bir fare ya da klavye bulunsun.
- Yazan her denemeden sonra not ettiğin değerleri geri yaz ve geri geldiğini gör, sonra sıradakine geç. Bir yazma hata verirse üst üste deneme; hata metnini sakla ve dur.

**Yalnızca okuyanlar**

1. **Ajazz AJ159, kararlılık testi. Yalnızca okur; ilk bu yapılmalı.**
   - Battery Hub'ı tepsiden kapat; test ayrı süreçtir ve cihaz sırasını uygulamayla paylaşmaz.
   - `src-tauri` klasöründe `cargo test ajazz_live_steady -- --ignored --nocapture` çalıştır (`dist/` yoksa önce kökte `npm run build`). Test adını atlama: adı verilmeyen `--ignored`, fareye yazan testleri de çalıştırır.
   - Bir kez yalnızca alıcıyla (`0x5007`), bir kez kablo takılıyken (`0x4026`; bu sırada alıcının satırında cevap çıkmayabilir). Test bitmeden durdurma, alıcıyı ve kabloyu çekme. Fare sonradan takılırsa alıcıyı çıkarıp tak.
   - Her blok için `10 of 10 answered` beklenir. Daha az cevap gelirse ya da `byte N:` satırı çıkarsa çıktıyı sakla ve incelenmeden 7. denemeye geçme.
   - Sonra Battery Hub'ı aç: pil hem alıcıda hem kabloda görünmeli.
2. **Aula klavye. Yalnızca okur.** Pil okunuyor ve klavye yazmaya devam ediyor. Pil kaybolursa ya da klavye takılırsa alıcıyı çıkarıp tak ve not et.
3. **Razer BlackShark V2 HyperSpeed, kapalı kulaklık. Yalnızca okur; cevap gelmeyince uyandırma çerçevesi de gönderir.** Önce kulaklık açıkken pil ve ayarlar görünmeli. Sonra pencere açıkken kulaklığı 2 dakika kapatıp aç: kart yaklaşık 30 saniye içinde dönmeli. Sonra pencere kapalıyken 5 dakika kapatıp aç: kart en geç 5 dakika kadar sonra dönmeli. Kulaklık kapalıyken kendiliğinden açılmamalı.
4. **Razer fare, varsa: pil. Yalnızca okur.** Deneysel destek kapalıyken pil okunuyor mu, değer doğru mu? Model listede yoksa pil çıkmaması beklenir.
5. **`093A` veya `18F8` kimlikli bir alıcı, varsa. Yalnızca okur.** Ajazz okuyucusu bunları artık sormuyor; karttaki ad ve pil durumu doğru mu?
6. **Poll süresi. Yalnızca günlük dosyasına bakılır.** Birkaç gün normal kullanımdan sonra `%LOCALAPPDATA%\Battery Hub\diagnostics.log` içindeki `[timing] slow poll` satırları eskisinden sık ya da uzun olmamalı. Kapalı bir Razer kulaklık takılıyken beş poll'da bir uzun satır beklenir. Sonraki denemeler bunu beklemek zorunda değil.

**Ayar yazanlar**

7. **Ajazz AJ159, DPI ve hız birlikte. Farenin kalıcı belleğine yazar.**
   - Yalnızca 1. deneme temiz çıktıysa yap. Etkin DPI kademesini, o kademenin DPI'sını ve hızı not et. Aydınlatma, uyku ve tuş atamaları da aynı bloklarda geri yazılır; bugünkü hallerini de not et. Battery Hub bunları geri getiremez; bozulurlarsa yalnızca Ajazz'ın kendi yapılandırıcısından düzeltilir.
   - Alıcıyla: aynı kademede DPI'yı ve hızı tek seferde değiştir (örneğin 1600 ve 1000 Hz), uygulanırken panoyu yenile. Uygulama başarılı olmalı. Hız değişince fare yeniden bağlanır, imleç kısa süre durabilir; bu sırada alıcıyı ve kabloyu çekme.
   - Sonra aynısını kabloda yap. Kabloda en çok 1000 Hz seçilebilir; eski hızın daha yüksekse onu alıcıyla geri yaz.
   - Geri alma: aynı kademeyi seç, eski DPI'yı ve hızı uygula. Sonra aydınlatma, uyku ve tuşların yerinde olduğuna bak.
   - Aynı DPI ikinci kez pencereden denenemez: değer değişmeyince "Uygula" düğmesi kapalı kalır. Bu durum yalnızca sahte cihazla sınandı.
8. **Logitech PRO X2 SUPERSTRIKE, DPI. Fareye yazar; değer kalıcı değildir.**
   - Önce G HUB'da görünen DPI'yı ve hızı not et, sonra G HUB'ı tepsiden kapat. Analog tuş ayarlarına bu denemede dokunma.
   - DPI'yı değiştir: fare host moduna geçer ve yeni DPI'yı kullanır.
   - Geri alma: "Farenin kendi profiline dön". Fare kendi belleğindeki profile geçer; bunun DPI'sı G HUB'da gördüğünden farklı olabilir. Bir dakika bekle: yazdığın DPI geri gelmemeli.
   - G HUB'ı yeniden aç ve Battery Hub'dan DPI değiştirmeyi dene: nedeni yazılarak reddedilmeli. Sonra G HUB'daki DPI ile hızın not ettiğin gibi olduğuna bak; değilse orada yeniden seç.
9. **Ajazz AJ159, oyun profili ve DPI kademeleri. Farenin kalıcı belleğine yazar.**
   - Yalnızca 7. deneme sorunsuz geçtiyse yap. Bütün kademelerin DPI'sını, etkin kademeyi ve hızı not et. Ajazz dışındaki fareleri çıkar ya da kapat; kural onlara da uygulanır.
   - Ayarlar > Oyunlar'da "Oyunları otomatik algıla" kapalı, masaüstü hızı "Önceki hız", masaüstü DPI'sı boş olsun. Kolay açılıp kapanan bir program için (örneğin `notepad.exe`) kural ekle: hız bugünkü hızın, DPI hiçbir kademede olmayan bir değer. Bu deneme için "Oyunda hız ve DPI'yı değiştir" seçeneğini aç.
   - Battery Hub penceresini kapat, program tepside kalsın; pencere kapalıyken fare daha seyrek okunur. Bir dakika bekle, farenin DPI düğmesine bas ve oyunu hemen aç. Oyunu en az 10 saniye önde tut, sonra kapat ve yarım dakika bekle.
   - Beklenen: pencerede bütün kademeler ve hız not ettiğin gibi. Etkin kademe, düğmeye basmadan önceki kademe olabilir; düğmeyle yeniden seçilir.
   - Geri alma: farklı çıkan her kademeyi ayarlar penceresinde seçip not ettiğin DPI'yı uygula, sonra eski kademeyi seç. Kuralı sil, oyun profillerini kapat.
10. **Logitech PRO X2 SUPERSTRIKE, oyun profili ve reddedilen geri yükleme. Fareye yazar; değer kalıcı değildir.**
    - Yalnızca 8. deneme sorunsuz geçtiyse yap. G HUB'da görünen DPI'yı ve hızı not et, G HUB'ı tepsiden kapat. Sonra Battery Hub'ın gösterdiği DPI'yı ve hızı da not et; geri gelecek olan bunlar. Başka fareleri çıkar ya da kapat.
    - Kuralı ve masaüstü ayarlarını 9. denemedeki gibi hazırla; DPI bugünkünden farklı olsun. Oyun profillerini aç.
    - Oyunu aç ve DPI'nın değiştiğini gör. Oyun açıkken G HUB'ı başlat, sonra oyunu kapat ve yarım dakika bekle. G HUB açık olduğu için geri yükleme reddedilir; `diagnostics.log` içinde `[game]` ile başlayan ve `refused` geçen bir satır çıkar.
    - Battery Hub'dan G HUB hâlâ açıkken çık; önce G HUB kapatılırsa geri yükleme çıkışta yapılır ve açılış denenmemiş olur. Sonra G HUB'ı tepsiden kapat, fareyi oynat ve Battery Hub'ı başlat.
    - Beklenen: Battery Hub'ın gösterdiği eski DPI ve hız bir dakika içinde geri gelir, günlükte `[game] restored` satırı çıkar.
    - Gelmezse: günlükteki `[game] restore … failed` satırını sakla. Fare uyuyor olabilir: fareyi oynat, "Cihaz ayarlarını değiştirme" seçeneğini açıp kapat; kapanınca yeniden denenir. Yine gelmezse eski değerleri ayarlar penceresinden uygula; bu, bekleyen kaydı da siler.
    - Geri alma: kuralı sil, oyun profillerini kapat, "Farenin kendi profiline dön" düğmesine bas. G HUB'ı aç ve DPI ile hızın ilk not ettiğin gibi olduğuna bak; değilse orada yeniden seç.
11. **Razer BlackShark V2 HyperSpeed, ayarlar. Kulaklığa yazar.** Önce kulaklığın ayarlar penceresindeki bütün değerlerini not et. Synapse tepsiden de kapalıyken yalnızca "Sidetone seviyesi"ni bir basamak değiştir; pencere yeni değeri göstermeli, öbür ayarlar aynı kalmalı. Geri alma: eski seviyeyi uygula. Sonra Synapse'i aç ve yeniden dene: reddedilmeli.
12. **Razer fare, varsa: DPI ve hız. Farenin kalıcı belleğine yazar.** Bu yol hiçbir Razer faresinde denenmedi.
    - Deneysel destek açık, Synapse tepsiden de kapalı olsun. DPI'yı ve hızı not et. Yatay ve dikey DPI'sı farklı ayarlanmış bir farede yapma: ikisine de aynı değer yazılır.
    - Battery Hub yalnızca 125, 500 ve 1000 Hz yazabilir. Pencerede seçili bir hız görünmüyorsa hızı değiştirme; eskisi buradan geri yazılamaz.
    - Geri alma: Battery Hub'ı kapatmadan eski DPI'yı ve hızı uygula. Yeniden başlatılırsa 16.000'in üstündeki eski bir DPI artık yazılamaz; o zaman Synapse'ten geri ver.

**İsteğe bağlı, en son: firmware**

13. **Gerçek bir G HUB güncellemesi. Cihaza firmware yazar; geri alınamaz.** Yalnızca bu güncellemeyi zaten istiyorsan yap, sırf deneme için hiç yapma. "Firmware'i güncelle" ve "Eminim, güncelle" düğmeleriyle Battery Hub, G HUB'a başlatma komutunu (`SET /dfu/start`) gönderir; G HUB da firmware'i fareye, alıcının güncellemesi varsa alıcıya da yazar. Eski sürüme dönmenin buradan bir yolu yok; yarıda kalan bir yükleme cihazı kullanılamaz bırakabilir.
    - Ön koşullar: pil dolu; G HUB kablo istiyorsa kablo takılı; G HUB ile Battery Hub açık ve cihaz ayarları penceresi açık kalacak; bilgisayar uykuya geçmeyecek; güncelleme boyunca fare çalışmayabileceği için başka bir fare ya da klavye hazır.
    - Güncelleme bitene kadar kabloyu ve alıcıyı çıkarma, bilgisayarı kapatma, G HUB'ı kapatma, Battery Hub'ı yeniden başlatma, `--json` ve `--scan-devices` çalıştırma.
    - "G HUB did not answer" hatası çıkarsa güncelleme başlamış olabilir: yeniden deneme, önce G HUB'a bak. Yükleme yarıda kalırsa G HUB'dan sürdür.
    - Bakılacaklar: pencere yükleme sırasında "G HUB firmware'i yüklüyor" demeli, bitince yeni sürümü göstermeli; Logitech kartı sonra yeniden okunmalı. Duraklamanın arka planda izlenmesi için ayrıca `GET /dfu/info` cevaplarının (`127.0.0.1:9010`) güncelleme boyunca kaydedilmesi gerekir. Bu kaydı tutan araç henüz yok; güncellemeden önce hazırlanmalı, yoksa yalnızca pencereye bak.

### Faz 2 — Güvenlik (0.7.0, Faz 1 ile aynı sürüm)

İş listesi, bulgular düzeltilince yayımlanır.

### Faz 3 — Kapsam: yazmayan yollar (0.7.1)

| İş | Kapsam |
|---|---|
| 3.1 Xbox (K1) | `XInputGetBatteryInformation`; dört basamaklı seviye, mevcut `stepped.rs` ile gösterilir. |
| 3.2 PlayStation ve Switch (K2) | DualSense Bluetooth `0x31` ve Switch Pro/Joy-Con/8BitDo'nun standart input raporu **pasif** okunur; komut gönderilmez. |
| 3.3 Logitech voltaj (K3) | `0x1001` milivolt → yüzde; `logitech_headset.rs` içindeki eğri yaklaşımı kullanılır, rozet "tahmini". |
| 3.4 BLE (K4) | Tüm pil servisleri, şarj durumu, bildirim aboneliği; keşif önbelleği. |
| 3.5 Çok pilli kart (K5) | `DeviceReading` isteğe bağlı hücre listesi alır (sol, sağ, kutu). Kart, tepsi, HUD, API, MQTT ve webhook en düşük hücreyi "ana" değer sayar; API'ye yeni alan eklenir, şema sürümü değişmez. |
| 3.6 Input raporu okuma (K7) | Arka uca `get_input_report` eklenir; pasif öğrenici input raporlarını da izler (plan 0.5'in açık kalan 10. maddesi). |
| 3.7 Model düzeyinde sahiplik (K6) | `covered_by_a_reader` VID yerine VID+PID/arayüz düzeyine iner. |
| 3.8 Birleştirme (K9) | Alıcı + Bluetooth çiftleri kapsayıcı kimliği ya da seri ile tek karta iner; aynı adlı iki Logitech cihazı ayrı kalır. |
| 3.9 Sistem pilleri (K12) | Ayarlar: "Dizüstü ve UPS pillerini göster" (varsayılan kapalı); sayfa `0x84` ayrıştırılır. |
| 3.10 AirPods/Beats (K11) | BLE yayın dinleyicisi; pasif, eşleme gerektirmez; sol/sağ/kutu 3.5'in kartına düşer. Deneysel bayrağın arkasında çıkar. |

### Faz 4 — Kapsam: protokol okuyucuları ve topluluk (0.7.2+)

| İş | Kapsam |
|---|---|
| 4.1 Döküm yeniden oynatma (K13) | Cihaz raporlarındaki son 400 HID çerçevesinden istek→yanıt fixture'ı üreten test düzeneği. Yeni okuyucu, donanım olmadan gerçek yanıt baytlarıyla sınanır. Faz 4'ün diğer işlerinin ön koşulu. |
| 4.2 Razer fare/klavye (K10) | PID başına işlem kimliği tablosu; HyperSpeed çoklu alıcıda yuva başına sorgu. |
| 4.3 SteelSeries / Corsair / HyperX fare ve klavye (K10) | Mevcut `known.rs` motoruna model kayıtları; her biri "Belgelendi" rozetiyle. |
| 4.4 Kural motoru (K7) | İmzalı kural, pasif input raporu konumunu da tarif edebilir (yazmasız kural). Böylece Keychron, Glorious, Pulsar, Lamzu, ASUS gibi markalar uygulama sürümü çıkmadan eklenir. |
| 4.5 Katalog içeriği (K8) | Bakımcı döngüsü işletilir: gelen raporlar → `build_locations.py` önerisi → inceleme → imza. Hedef: ilk 20 kayıt. |
| 4.6 Belgeler | `docs/cihaz-protokolleri.md` ve README, kodla uyuşacak biçimde güncellenir. |

Kapsam dışı kalanlar: Bose, JBL, Samsung, Sennheiser, Jabra satıcı protokolleri (Windows değeriyle yetinilir) ve telefonlar.

### Faz 5 — Tema altyapısı ve özel palet (0.8.0, Faz 1–4'ten bağımsız)

| İş | Kapsam | Bitti sayılır |
|---|---|---|
| 5.1 Kontrast testi (T2) | Vitest `palettes.css` ve `theme.css` dosyalarını ayrıştırır; her temada, açık ve koyuda, metin belirteçlerinin gerçekten üzerine yazıldığı zeminlerde ≥ 4.5:1 ister. Eşiğin altındaki değerler düzeltilir. | Test geçiyor; yeni tema eklemek testi otomatik kapsıyor |
| 5.2 Özel palet (T1) | Kullanıcı üç renk seçer: zemin, panel, vurgu. Kalan belirteçler CSS `color-mix` ile türetilir; metin rengi zemin parlaklığına göre açık ya da koyu seçilir. Kontrast eşiğin altındaysa seçicinin yanında uyarı çıkar ve metin rengi kendiliğinden düzeltilir. En fazla 8 adlandırılmış palet saklanır. Ayar doğrulaması bugünkü kuralı izler: yalnızca `#rrggbb`. | Ayarlar > Görünüm'de canlı önizleme; yeniden başlatmada ilk kare doğru renkte |
| 5.3 Tema dosyası (T3) | Yalnızca ad ve onaltılık renkler içeren küçük bir JSON; katı şema, bilinmeyen alan reddedilir. Dışa/içe aktarma Görünüm sekmesinden. **Yedek biçiminden ayrı**. | Kötü biçimli dosya testi |
| 5.4 Birleşim denetimi (T4) | CI'daki `e2e/smoke.mjs` her stil × tema × açık/koyu birleşimini gezer; yatay taşma, sıfır boyutlu kart ve görünmeyen metin olmadığını sayfa içi betikle denetler. Yeni bağımlılık yok. | CI yeşil |
| 5.5 HUD temayı izler (T5) | Görünüm'de "HUD temayı izlesin"; açıkken HUD rengi temanın panel renginden gelir. | Tema değişince HUD rengi değişiyor |

Özel palet için düşünülen diğer yollar: on beş belirtecin tümünü tek tek düzenletmek (okunmaz birleşimler üretir, kontrastı korumak imkânsızlaşır) ve yalnızca dosyadan tema yüklemek (çoğu kullanıcı dosya düzenlemez). İkisi de reddedildi.

### Faz 6 — Yeni stiller ve temalar (0.8.1)

Her stil yazılmadan önce tarayıcıda maket olarak gösterilir ve onaylanır.

Stil adayları:

| Stil | Fikir |
|---|---|
| Fluent | Windows 11 görünümü: gerçek Mica/Acrylic pencere malzemesi, yumuşak köşeler, sistem yazı tipi. Pencerenin `transparent` olması ve `core:window:allow-set-effects` izni gerekir; WebView bellek maliyeti ölçülmeden varsayılan yapılmaz. |
| Bento | Farklı boyutlu karolar; en düşük pilli cihaz büyük karo, diğerleri küçük. |
| Terminal | Eş aralıklı yazı, satır tabanlı tablo, ASCII pil çubuğu. |
| Soft | Büyük köşe yarıçapı, geniş boşluk, yumuşak gölgeler, büyük yüzde rakamı. |

Tema adayları: Dracula, Gruvbox, Solarized, Catppuccin (Latte ve Mocha), OLED siyahı, yüksek kontrast, ve "Windows vurgu rengini izle".

Mevcut stil yapısı korunur (stil başına 10–40 satır seçici); ortak belirteçlere geçiş yalnızca aynı geçersiz kılma üç stilde tekrar ederse yapılır.

## 6. Riskler

| Risk | Önlem |
|---|---|
| Faz 1 düzeltmeleri bugün çalışan bir cihazı okunamaz yapar (ör. `1A2C` VID'li gerçek bir Ajazz) | Kaldırılan her VID için cihaz raporlarında kanıt aranır; kanıt varsa PID tabloya girer. Kart "bu cihaz için rapor gönder" bağlantısı gösterir |
| Cihaz kilidi poll'u yavaşlatır | Kilit cihaz başına; farklı cihazlar paralel kalır. Poll süresi öncesi/sonrası günlükten ölçülür |
| Hiçbir düzeltme donanımda denenmedi | Döküm yeniden oynatma (4.1) ve "kime yazılır" testi (1.1); yayın öncesi eldeki cihazlarla (Ajazz `3151:5007`, Aula `3554:FA09`, BlackShark V2 HyperSpeed) elle deneme |
| Pasif input okuma başka uygulamanın girdisini etkiler | Windows'ta HID okuma paylaşımlıdır; yine de pilot cihazda doğrulanır (plan 0.5'ten açık kalan madde) |
| AirPods yayın biçimi belgelenmemiş, değişebilir | Deneysel bayrak; değer "tahmini" rozetiyle |
| Özel palet okunmaz renk üretir | Metin rengi kendiliğinden seçilir; kontrast uyarısı; "varsayılana dön" düğmesi |
| Mica saydam pencere RAM ve çizim maliyetini artırır | Yalnızca Fluent stilinde açılır; ölçülür; diğer stiller bugünkü opak pencerede kalır |

## 7. Açık kararlar

1. **Dizüstü ve UPS pilleri** gösterilsin mi (3.9)? Bugün bilerek gizli: "Battery Hub çevre birimleri içindir".
2. Faz 6'daki dört stil ve yedi tema adayından hangileri yapılsın?

## 8. Bu planın kapsamadıkları

- Tarama şunları okumadı: `audio.rs`, `game_watch.rs`, `shortcut.rs`, `soundcore.rs`, `stepped.rs`, Rainmeter ve Stream Deck eklentileri, Docker dosyası, kaldırma betikleri.
- Bağımlılık güvenlik duyuruları ağdan sorgulanmadı; `cargo-deny` ve `audit.yml` CI'da çalışıyor.
- Her faz, başlamadan önce görev düzeyinde ayrı bir uygulama planı alır; bu belge yol haritasıdır.

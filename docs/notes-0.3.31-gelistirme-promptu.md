# Battery Hub — Geliştirme Görevi

Sen bu repodaki Battery Hub uygulaması üzerinde çalışan kıdemli bir Rust + TypeScript geliştiricisisin. Battery Hub, Windows için çok markalı bir kablosuz cihaz pil izleyicisi (Tauri 2 + React 19 + Tailwind 4, sürüm 0.3.31). Başlamadan önce `README.md`, `RELEASE.md`, `src-tauri/src/lib.rs`, `src-tauri/src/devices/mod.rs` ve `src/App.tsx` dosyalarını oku ve mevcut mimariyi anla.

## Uyulması gereken kurallar

- **Yüzde uydurma yok.** Otomatik okuyucular asla tahmini bir pil yüzdesi göstermez. Tahminler (kalan süre, sağlık vb.) her zaman tahmin olduğu belli olacak şekilde etiketlenir.
- Mevcut testlerin hepsi geçmeye devam etmeli. Yeni mantık için birim testi yaz.
- Kullanıcıya görünen her metin `src/i18n/lang/` altındaki her dil dosyasına (`tr.ts`, `en.ts`, …) eklenir.
- Kapatılan pencere WebView2'yi yok eder. Arka planda çalışması gereken her şey (geçmiş, bildirim, API) Rust tray sürecinde çalışır, UI açık olmasa da devam eder.
- Arka plan iş parçacıklarında `unwrap()` kullanma. Hataları logla ve devam et.
- Her aşamayı ayrı bir dalda ve PR'da yap. Sürüm numarasını artır, README'yi güncelle.
- Bir özellik donanım ya da protokol nedeniyle bir cihazda mümkün değilse, desteklenmediğini açıkça göster; sahte veri üretme.

## Aşama 1 — Güvenlik ve altyapı

1. **Discord webhook'u binary'den çıkar.** Şu an `lib.rs` içinde (`REPORT_WEBHOOK`, `report-webhook.url`'den derleme anında gömülüyor). Raporlar, gerçek webhook'u gizli tutan küçük bir aracı uç noktaya (ör. Cloudflare Worker) gitsin. Aracı uç noktanın örnek kodunu `scripts/report-relay/` altına ekle: rate limit, boyut sınırı ve basit doğrulama içersin.
2. **Otomatik güncelleme.** `tauri-plugin-updater` ekle. GitHub Releases + imzalı `latest.json` manifesti kullan. Ayarlar > Genel'e "Güncellemeleri otomatik denetle" seçeneği ve elle denetleme düğmesi koy.
3. **CI.** `.github/workflows/ci.yml` oluştur: her PR'da `cargo test`, Docker'daki `--target test` (clippy, Windows hedefi), `tsc` ve frontend testleri çalışsın.

## Aşama 2 — Kod sağlığı

1. `src-tauri/src/lib.rs` (≈3000 satır) dosyasını davranış değiştirmeden modüllere böl: `poll.rs`, `charge.rs` (`judge_charge` ve ilgili sabitler), `history.rs`, `report.rs`, `commands.rs`, `tray.rs`. Testleri ilgili modüle taşı.
2. `src-tauri/src/devices/mod.rs` ve `src/App.tsx` için de aynısını yap (App.tsx'i hook'lara ve alt bileşenlere ayır).
3. Arka plan kodundaki `unwrap()` çağrılarını (≈89 adet) gözden geçir; poll döngüsündekileri öncelikle düzelt.
4. Vitest ekle; en azından `src/lib/bridge.ts` ve `src/lib/images.ts` için test yaz.
5. `judge_charge` sabitlerini tek bir kaynaktan (ör. `src-tauri/charge-rules.json`) oku; hem Rust hem `scripts/battery-watch.py` aynı dosyayı kullansın. İkisinin aynı girdiye aynı sonucu verdiğini gösteren bir test ekle.

## Aşama 3 — Boyut

1. `public/products/` altındaki ürün resimlerini (≈32 MB) kaliteyi koruyarak WebP'ye çevir; `build-product-db.py` de bundan sonra WebP üretsin.
2. İsteğe bağlı ikinci adım: resim veritabanını bundle'dan çıkar, yalnızca eşleşen cihazın resmini ilk ihtiyaçta GitHub'dan indir ve mevcut yerel önbelleğe (`%LOCALAPPDATA%\Battery Hub\images`) koy. Çevrimdışıyken mevcut yedek sırası (Windows küçük resmi → tür silueti) aynen çalışsın.

## Aşama 4 — Pil zekâsı

1. **Pil geçmişi grafiği.** Tray süreci her cihaz için zaman damgalı okumaları sınırlı bir halka arabellekte (ör. 30 gün) saklasın. Kartta son 7 günün sparkline'ı, `ChargeStatsModal` içinde ayrıntılı grafik olsun.
2. **Tahmini kalan süre.** Gerçek kullanım süresinden hesapla; kartta "≈ 2 gün 4 saat" biçiminde, tahmin olduğu belli olacak şekilde göster. Yeterli veri yoksa gösterme.
3. **Akıllı şarj hatırlatıcısı.** Günlük kullanım alışkanlığından (hangi saatlerde ne kadar kullanılıyor) yarınki tipik kullanıma yetip yetmeyeceğini tahmin et ve akşam bildirim gönder.
4. **Cihaz başına uyarı eşiği.** Her cihaz için ayrı düşük pil eşiği; varsayılan cihaz türüne göre (mouse %20, kulaklık %10 vb.).
5. **Şarj bildirimleri.** "Tamamen doldu" ve isteğe bağlı "%80'e ulaştı, pil ömrü için kabloyu çıkarabilirsin" bildirimleri.
6. **Pil sağlığı.** Tam doludan boşalmaya kadar geçen sürenin aylar içindeki eğilimiyle "kapasite ≈ %85" gibi bir tahmin üret. Ürün veritabanına isteğe bağlı `ratedHours` alanı ekle ve ölçülen süreyle karşılaştır.
7. **CSV dışa aktarma.** Geçmiş ve şarj istatistikleri CSV olarak dışa aktarılabilsin.
8. **Sesli uyarı.** Düşük pil için seçilebilir bir ses (Ayarlar > Uyarılar).

## Aşama 5 — Oyuncu deneyimi

1. **Tray ikonunda en düşük pil.** Tray ikonuna en düşük pil yüzdesini yaz ya da seviyeye göre renklendir (16 px'te okunaklı olmalı; `make-icons.py`'deki küçük boyut notlarını dikkate al).
2. **Oyun modu.** Tam ekran uygulama algılanınca normal bildirimleri bastır; yalnızca kritik seviyede küçük ve sessiz bir uyarı göster.
3. **Global kısayol.** Varsayılan Ctrl+Alt+B ile tray popover'ını aç; kısayol ayarlardan değiştirilebilsin.
4. **Xbox Game Bar widget'ı.** Oyun içinde Win+G ile pil seviyelerini gösteren bir widget. Ayrı bir paket gerekiyorsa veriyi Aşama 6'daki yerel API'den okusun. Fizibiliteyi önce kısa bir notla değerlendir.

## Aşama 6 — Entegrasyonlar

1. **Yerel API.** Tray sürecinde yalnızca `127.0.0.1` üzerinde dinleyen, varsayılan olarak kapalı bir HTTP + WebSocket sunucusu: `GET /devices` (JSON), `WS /events` (değişiklik akışı). Ayarlardan açılıp portu seçilebilsin; isteğe bağlı token desteği olsun. JSON şemasını README'de belgele ve Stream Deck, Rainmeter, OBS ve Home Assistant için kısa örnekler ekle.
2. **Komut satırı.** `battery-hub.exe --json` mevcut durumu stdout'a JSON olarak yazıp çıksın.
3. **Telefona bildirim.** ntfy.sh ve Pushover desteği; ayarlardan konu/anahtar girilsin, "Test gönder" düğmesi olsun.

## Aşama 7 — Cihaz kontrolü

1. `MouseSettingsModal` modelini diğer türlere genişlet. Protokol desteği olan cihazlarda kulaklık ayarları (sidetone, EQ, otomatik kapanma) ve klavye ayarları (uyku süresi, RGB parlaklığı). Önce Razer, Logitech ve SteelSeries okuyucularının hangi ayarları gerçekten desteklediğini çıkar; desteklenmeyen hiçbir şeyi gösterme.
2. **Ses çıkışını otomatik değiştirme.** Kulaklık bağlanınca Windows varsayılan ses çıkışını ona geçir, bağlantı kopunca önceki cihaza dön (ayarlardan açılıp kapatılsın).
3. **Firmware sürümü.** Vendor protokolü bildiriyorsa kartta göster.
4. **Topluluk kataloğu.** "Cihaz Ekle" ile kullanıcının onayladığı `VID:PID:usage page:report ID:byte offset` bilgisi, kullanıcı açıkça izin verirse rapor olarak gönderilebilsin.

## Aşama 8 — Arayüz ve belgeler

1. Cihazları gizleme ve başa sabitleme (yoksa ekle).
2. Erişilebilirlik: tüm arayüzde klavyeyle gezinme, görünür odak, ekran okuyucu etiketleri.
3. Yeni diller: Almanca, İspanyolca, Rusça (i18n altyapısı hazır).
4. README'deki eski NSIS yolunu (`0.2.4`) düzelt. Smart App Control ve imzalama bölümlerini `RELEASE.md`'ye taşı; README kullanıcı odaklı kalsın.

## Çalışma şekli

- Her aşamaya başlamadan önce kısa bir plan yaz (değişecek dosyalar, yeni modüller, riskler) ve onay iste.
- Bir aşama bitince: testler yeşil, `tsc` temiz, clippy uyarısız; değişikliklerin kısa bir özetini ve elle test adımlarını yaz.
- Belirsiz bir tasarım kararında (ör. API portu, veri saklama süresi) varsayılanı seç, gerekçesini PR açıklamasına yaz ve devam et.

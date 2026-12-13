# Fork lisans ve marka incelemesi (2026-12-13)

- Kapsam: `git ls-files` ile izlenen 1319 dosya.
- Ön durum (HEAD): `4260d0a`.
- Amaç: bu depo CapCraft'ın fork'u olduğu için lisans yükümlülüklerini doğrulamak ve "CapCraft" adını Aurora'ya çevirirken atıfları korumak.

## 1. Yöntem

- "capcraft" geçen 256 dosyadaki 1328 geçiş (büyük/küçük harf duyarsız) sınıflandırıldı. Kullanıcıya görünen metinler (strings.xml, Kotlin string literal'leri, belgeler, NOTICE'ler) tek tek okundu. Paket adı, crate adı, JNI sembolü, Gradle özelliği, CI sırrı ve kalıcı veri anahtarları desen esaslı sınıflandırıldı.
- 246 `.rs`/`.kt` dosyasında SPDX ve telif satırları sayıldı: 178 dosyada başlık var, 68 dosyada yok.
- Lisans dosyaları upstream ile karşılaştırıldı (`raw.githubusercontent.com/jub0t/concat`).
- Sınır: 1319 dosyanın her satırı elle okunmadı; yukarıdaki sınıflandırma ve bu depo için risk taşıyan tüm kategoriler kapsandı.

## 2. Lisans bulguları

| # | Konu | Durum | Kanıt |
|---|---|---|---|
| L1 | `LICENSE` metni | Değişmemiş | `sha256 0d96a4ff68ad6d4b6f1f30f713b18d5184912ba8dd389f86aa7710db079abcb0`, upstream Concat `LICENSE` ile bayt bayt aynı, 661 satır, AGPL-3.0-or-later. |
| L2 | Telif bildirimleri | Korundu | 142 SPDX satırı "Jareer Abdullah and Concat contributors", 15 satır "Jareer and Concat contributors", 36 satır "CapCraft contributors". `NOTICE` satır 2 "ArtCraft Team and the CapCraft contributors". Bunlar yeniden adlandırılmadı; telif sahiplerinin adını değiştirmek atfı bozar. |
| L3 | Değişiklik bildirimi (AGPL §5a) | Eklendi | Önceden Aurora'nın değiştirildiğine dair bir bildirim yoktu. `NOTICE` ve `src/crates/capcraft-android/NOTICE.md` artık 2026-12-13 tarihli değişiklik bildirimi içeriyor. |
| L4 | Kaynak bağlantısı | Düzeltildi | `HomeScreen.kt` "Kaynak kodu" bağlantısı `artcraft-android/capcraft-android` (upstream CapCraft) gösteriyordu. Dağıtılan kod Aurora'nın fork'u olduğundan `revan44555/Aurora` yapıldı. |
| L5 | Concat marka politikası | Uyumlu | Upstream `TRADEMARK.md`: değiştirilmiş sürüm kendi adını ve ikonunu kullanmalı; "a fork of Concat" gibi nominatif ifadeler serbest. Uygulama adı Aurora; "Concat" yalnızca "Concat motoru" biçiminde geçiyor. Depoda Concat logosu bulunmadı (dosya adı taraması). |
| L6 | Ticari lisans | Kapsam dışı | Upstream `LICENSING.md`: Concat ticari lisansı yalnızca sahibiyle yazılı anlaşmayla verilir. Bu fork AGPL altında; ticari lisans bu depoya uygulanmaz. |
| L7 | Katkı lisansı | Kapsam dışı | Upstream katkılar MIT No Attribution ve CLA ile geliyor; bu depo bunu değiştirmez. |
| L8 | Slint (GPL-3.0-only) | Açık | `THIRD_PARTY_NOTICES.md` Slint bölümü `src/crates/concat` masaüstü crate'ine ait. Bu depoda `src/crates/concat` yok; bölüm Android kodu için geçerli değil. Metin upstream'den olduğu gibi kaldı. |
| L9 | Apache-2.0 metni | Açık | `src/crates/capcraft-android/android/graphics-path-native/` dizininde ayrı `LICENSE` yok. APK'da Apache-2.0 metni olup olmadığı (`LICENSE-material-symbols.txt`) doğrulanmalı. |
| L10 | Font lisansları | Tamam | `src/crates/concat-text/fonts/LICENSE-*.txt` dosyaları mevcut. |
| L11 | Aurora adı | Açık | "Aurora" adında ticari marka çakışması olup olmadığı bu inceleme kapsamında kontrol edilmedi. Dağıtımdan önce kontrol edilmeli. |

## 3. Yapılan değişiklikler

Kullanıcıya görünen metinler:
- `values/strings.xml` ve `values-tr/strings.xml`: `about_blurb` (Aurora'nın CapCraft'ın fork'u olduğu ve Concat motoru üzerine kurulduğu), `licences_capcraft`, `picker_partial`, `export_tip_leave`.
- Türkçe `about_disclaimer` cümlesi düzeltildi: önceki "onlarca desteklenmez" anlamsızdı; "onlar tarafından onaylanmamıştır" yapıldı.
- `ExportScreen.kt` (2 yer) ve `EditorViewModel.kt`: dışa aktarılan dosya öneki `CapCraft_` → `Aurora_`. Önek hiçbir yerde geri okunmuyor.

Belgeler ve lisans metinleri:
- `README.md`: "community fork and rebrand" ifadesi, CapCraft katkıcılarına atıf, lisans bölümünde değişiklik notu.
- `NOTICE` ve `src/crates/capcraft-android/NOTICE.md`: başlıklar Aurora, köken zinciri (Concat → CapCraft → Aurora), değişiklik bildirimi.

Kod yorumları ve metaveri:
- `HomeScreen.kt` kaynak bağlantısı ve KDoc yorumu.
- `concat-effects/src/lib.rs` yorumu, `concat.mask/effect.toml` başlık yorumu, `capcraft-android/Cargo.toml` açıklaması.

## 4. Bilerek değiştirilmeyenler

| Kategori | Örnek | Neden |
|---|---|---|
| Kalıcı veri anahtarları | `"capcraftBeats"`, `"capcraftCaptions"`, `"capcraftLinkage"`, `"capcraft-settings"` | Proje ve tercih dosyalarında saklanıyor; değiştirmek mevcut projeleri bozar. |
| Efekt kimlikleri | `capcraft.glow`, `capcraft.straighten` … (`concat-effects/packages/capcraft.*`) | Projelerde kimlikle kayıtlı; yeniden adlandırmak bozar. |
| Paket, namespace, applicationId | `io.github.artcraftandroid.capcraft` | Kurulum kimliği ve imza; değişiklik yeni bir uygulama gibi davranır. Yerelde Kotlin derlenemediği için riskli. |
| Native kütüphane ve JNI | `libcapcraft_android.so`, `Java_..._capcraft_NativeContext_init`, `capcraft_android` | `System.loadLibrary` ve UniFFI ile birlikte değişmeli; yerelde derlenemez. |
| CI sırları ve Gradle özellikleri | `CAPCRAFT_KEYSTORE`, `capcraft.abis`, `capcraft.version` | Depo ayarlarında tanımlı; değiştirmek yayın hattını kırar. |
| Log etiketleri | `"CapCraft"` (4 yer) | Dahili; kayıt ayrıştırıcıları buna bağlı olabilir. |
| Telif satırları | "CapCraft contributors" | Telif sahibi adı; değiştirilmez (L2). |
| Ekran görüntüleri | `docs/images/editor.png`, `text.png` ("Made with CapCraft") | Görüntünün içeriği CapCraft gösteriyor; yalnızca yeni ekran görüntüleriyle düzeltilebilir. Alt metinler görüntüyü doğru tanımlıyor diye bırakıldı. |
| Araştırma belgelerinin bağlantıları | `docs/research/*.md` içindeki SHA'lı GitHub bağlantıları | Sabitlenmiş commit'lere işaret ediyor; yol adları değişmeden kalmalı. |

## 5. Önerilen sonraki adımlar

1. Paket adı ve applicationId'nin Aurora'ya taşınması ayrı bir batch olmalı: Kotlin paket dizinleri, `namespace`, `applicationId`, JNI sembolleri, `libcapcraft_android`, CI sırları. Yerel derleme olmadan yapılmamalı; kurulum kimliği değişeceği için kullanıcıya bağlı bir karar.
2. Yeni ekran görüntüleri alınınca `README.md` alt metinleri ve görüntüler birlikte güncellenmeli.
3. L8 ve L9 için doğrulama.
4. L11 için marka kontrolü.

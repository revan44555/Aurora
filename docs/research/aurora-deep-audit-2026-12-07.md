# Aurora — derin teknik denetim ve kanıt kaydı

- Denetim tarihi: 2026-12-07
- Depo: https://github.com/revan44555/Aurora
- İncelenen dal: `main`
- İncelenen HEAD: `cf3794ff9baa42a9a538d37516dc4f4b634e02f4`
- Önceki karşılaştırma tabanı: `76b45bc2140ac1822b1c5d3c75e00e7f7c7aac9a`
- Karşılaştırma: 41 commit ileri, 0 commit geri
- Çalışma kuralı: yalnızca `main`; yeni dal oluşturulmadı.

> Bu belge kaynak kodu ve GitHub API üzerinden doğrulanabilen bulguları kaydeder. Fiziksel Android cihaz ölçümü veya başarılı CI çalışması bulunmayan hiçbir performans iddiası sonuç olarak sunulmamıştır. Bu, bütün 1.611 depo girdisinin satır satır denetlendiği anlamına gelmez; odak Android import, preview, cache, GPU render/readback, NV12 ve export kritik yoludur.

## 1. Denetim yöntemi ve kaynak anlık görüntüsü

- GitHub repo metadata: public, varsayılan dal `main`, arşiv değil, push/admin izni mevcut.
- Recursive Git tree: 1.611 kayıt, `truncated=false`.
- GitHub compare API: `76b45bc...` → `cf3794f...`; 41 commit ileri, 0 geri. Karşılaştırmada NV12/export değişiklikleri altı dosyada görünüyor: release workflow, concat-export, compositor, GPU, GPU tests ve YUV converter.
- Kaynaklar HEAD commit sabitlenmiş bağlantılarla aşağıda verilmiştir. Böylece kanıtlar daha sonra dosyalar değişse bile aynı revision üzerinden açılabilir.

## 2. Doğrulanmış mimari

1. Android UI: Kotlin + Jetpack Compose.
2. Native bridge: UniFFI ile Kotlin ↔ Rust.
3. Rust workspace: `concat-core`, `concat-media`, `concat-render`, `concat-export`, `concat-host`, Android binding crate ve diğer işlevsel crate'ler.
4. GPU: wgpu 30; compositor final frame'i GPU üzerinde çözüyor.
5. Medya: FFmpeg tabanlı decode/encode; sherpa-onnx ve ONNX tabanlı isteğe bağlı cihaz içi AI özellikleri.
6. Minimum Android API 29; release workflow arm64 Android APK üretimi yapıyor.

Kaynaklar:
- [README / ürün ve build açıklaması](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/README.md)
- [Cargo workspace ve wgpu sürümü](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/Cargo.toml)
- [Android manifest](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/AndroidManifest.xml)

## 3. Olumlu ve kaynakla doğrulanan uygulamalar

### 3.1 Medya içe aktarma ölçümü

`Media.importUri` şu aşamaları ayrı ölçüyor: metadata/display name, MIME lookup, input stream açılışı, kopyalama, read/write toplam ve maksimum süreleri, çağrı sayısı, kopyalanan bayt, throughput ve proje indeksleme. İlerleme olayı 16 MiB veri kopyalandığında veya 2 saniye geçtiğinde yazılıyor. Kopyalama 64 KiB tampon kullanıyor. Native Rust media registration süresi ayrıca `registerImportedMedia` ile ölçülüyor.

Kanıt:
- [Media.kt import pipeline, satır 19–135](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/engine/Media.kt#L19-L135)
- [EditorViewModel native registration, satır 445–478](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/ui/editor/EditorViewModel.kt#L445-L478)

Gizlilik açısından olumlu: tanılama olayları medya URI'sini, dosya yolunu, dosya adını veya kullanıcı metnini yazmamak üzere tasarlanmış. Rust diagnostic bridge event adını ve detay uzunluğunu sınırlandırıyor.
- [diagnostic_event ve trim_memory](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/src/lib.rs#L208-L247)

### 3.2 Preview ve timeline ölçümü

Rust preview tarafında plan oluşturma, kaynak çözümleme/decode ve piksel kompozisyon süreleri ayrılmış. Cache hit/miss/eviction, decoder call ve seek süreleri, prefetch kuyruğu ve worker doluluğu slow-frame olaylarına ekleniyor.

Android playback özetleri FPS, atlanan frame, engine request süresi, RGBA→Bitmap kopya süresi, process CPU, PSS, Java/native heap, ART GC, thermal status, frame deadline aşımları ve adaptive preview ölçeğini kaydediyor. Scrub özeti engine süresi ile Bitmap kopyasını ayrı tutuyor. Preview için aynı boyutlu mutable Bitmap'ler yeniden kullanılıyor; bu tahsis sayısını azaltır ama pixel kopyasını ortadan kaldırmaz.

Kanıt:
- [Rust preview diagnostics](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-host/src/preview.rs#L396-L480)
- [Android scrub/playback metrics ve frame buffers](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/ui/editor/EditorScreen.kt#L335-L560)
- [Bitmap byte copy](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/engine/Engine.kt#L32-L44)

### 3.3 Cache ve scheduler

- Source ve treated frame cache'leri ayrı LRU byte bütçelerine sahip.
- Cache occupancy, hit/miss, decode/seek ve eviction sayaçları mevcut.
- Prefetch scheduler playback, filmstrip, poster, waveform, artwork ve proxy işleri için öncelik kuyruğu ve queue-wait ölçümleri tutuyor.
- Background işlerin playback için bir worker rezerve etmesi amaçlanmış.
- Android `ActivityManager.memoryClass` değeri Rust'a aktarılıyor; frame-cache bütçesi fiziksel RAM bütçesinin yanında uygulama memory class değerinin dörtte biriyle sınırlandırılıyor.

Kanıt:
- [ReaderPool cache budget](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-media/src/pool.rs#L640-L808)
- [Cache metrics](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-media/src/pool.rs#L908-L940)
- [Scheduler stats and priorities](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-media/src/prefetch.rs#L165-L245)

### 3.4 GPU readback ve NV12 export

Kaynakta şu tasarım mevcut:
- GPU readback ring: 3 slot.
- Export loop: en fazla 2 GPU frame in-flight.
- Encoder worker: ayrı `aurora-export-encoder` thread ve capacity-2 bounded queue.
- Submit sonrası staging buffer `map_async` ile map ediliyor; collect frame sırasını koruyor, mapped view kopyalandıktan sonra buffer unmap ediliyor.
- SDR, alpha içermeyen, çift boyutlu ve uygun encoder/adapter kombinasyonlarında final compositor texture'ı GPU compute ile NV12'e dönüştürülüyor; RGBA readback yerine NV12 buffer readback ediliyor.
- NV12 layout, buffer boyutu ve device compute/storage limitleri kontrol ediliyor.
- HDR, alpha, odd dimensions, unsupported adapter/encoder, transition ve hata yolları için RGBA/synchronous fallback mevcut.

Kanıt:
- [Readback slot yapısı](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-render/src/gpu.rs#L729-L748)
- [GPU collect, mapped-range kopyalama ve unmap](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-render/src/gpu.rs#L3869-L4022)
- [GPU submit ve map_async](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-render/src/gpu.rs#L4104-L4297)
- [NV12 output layout ve compute dispatch](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-render/src/yuv.rs#L254-L365)
- [Export NV12 eligibility and fallbacks](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-export/src/lib.rs#L2273-L2435)
- [Encoder worker and bounded queue](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-export/src/lib.rs#L1158-L1378)

## 4. Kanıtlanmış riskler ve eksikler

### R1 — CI/release doğrulaması şu anda kanıtlanamıyor (yüksek)

GitHub API denetim anında:
- Release workflow: `active`.
- `actions/runs?per_page=30`: `total_count=0`, `workflow_runs=[]`.
- HEAD commit check-runs: `total_count=0`, `check_runs=[]`.
- Daha önce raporlanan run ID `47811830355` API'de 404 dönüyor.
- Dolayısıyla NV12 layout/GPU/encoder testlerinin veya APK build'inin son HEAD'de geçtiğine dair erişilebilir kanıt yok.

Workflow kaynakta ilgili test komutlarını içeriyor; kaynakta test komutu bulunması testin başarıyla çalıştığını kanıtlamaz:
- [Release workflow ve test adımları](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/.github/workflows/release.yml#L1-L125)

Ek release-gate açığı:
- `main` branch API sonucu `protected=false`.
- Branch protection `enabled=false`; required status check listesi boş.
- Workflow build aşamasında `cargo fmt` ve `cargo clippy` çalıştırmıyor. Rust testleri belirli seçilmiş filtrelerle çağrılıyor; tam workspace test turu değil.
- Macrobenchmark modülü `compileReleaseKotlin` ile derleniyor; workflow'da `connectedCheck` yok. Yani cihaz üzerinde Macrobenchmark yürütülmüyor.

Kanıt API uçları:
- [main branch protection durumu](https://api.github.com/repos/revan44555/Aurora/branches/main)
- [Actions run listesi](https://api.github.com/repos/revan44555/Aurora/actions/runs?per_page=30)
- [HEAD check-runs](https://api.github.com/repos/revan44555/Aurora/commits/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/check-runs)
- [Release workflow](https://api.github.com/repos/revan44555/Aurora/actions/workflows/release.yml)

### R2 — Import sırasında bloklanan read için canlı heartbeat yok (orta)

`Media.importUri` coroutine iptalini `source.read(buffer)` öncesi ve sonrasında kontrol ediyor. Ancak `source.read` veya `output.write` bloklanırken progress event üretilmiyor; progress kontrolü ancak read/write tamamlandıktan sonra çalışıyor. Bu nedenle bir ContentResolver/provider çağrısı uzun süre bloklanırsa log o aralıkta sessiz kalabilir. `ensureActive()` de bloklanan InputStream çağrısını kendi başına kesmez. Ayrıca `Threads.mediaIo` tek paralellikli dispatcher; bir provider okuması uzarsa sonraki import kopyaları da sırada bekler.

Kanıt:
- [Media.kt read/write loop](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/engine/Media.kt#L61-L130)
- [Single-lane media IO dispatcher](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/engine/Engine.kt#L10-L25)

Öneri: read/write çağrısı öncesi/sonrası ayrı olay ve süre eşikleri, iptal geldiğinde açık stream'i kapatabilen cancellation hook, provider türüne göre kontrollü timeout/diagnostic. Bu değişiklikler önce büyük yerel dosya ve cloud-backed ContentProvider testleriyle ölçülmeli.

### R3 — Import hedef dosyası kopya bitmeden final adla açılıyor (orta)

`uniqueFile` final dosya adını `createNewFile()` ile ayırıyor; ardından `FileOutputStream(destination)` aynı final path'e yazıyor. Normal exception/cancellation yolunda dosya siliniyor. Ancak process kill, güç kaybı veya uygulamanın aniden sonlandırılması catch bloğunu çalıştırmayabilir ve kısmi final dosya bırakabilir.

Öneri: aynı klasörde `.part` dosyasına yaz, flush/close ve doğrulama sonrası atomik rename ile final dosyayı yayımla; başlangıçta eski `.part` dosyalarını temizle. Rename davranışı ve dosya sistemi koşulları Android cihazlarda test edilmeli.

Kanıt:
- [uniqueFile reservation ve final destination write](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/engine/Media.kt#L19-L135)
- [uniqueFile implementation](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/engine/Media.kt#L181-L214)

### R4 — Preview hâlâ RGBA CPU kopyası yapıyor; 16-bit bridge 8-bit'e indiriyor (orta)

Rust `Picture.of` 16-bit channel örneklerinde her iki byte'tan yalnızca high byte'ı alarak 8-bit RGBA üretir. Kotlin `intoBitmap` aynı boyuttaki Bitmap'i yeniden kullansa da `copyPixelsFromBuffer` ile her frame'in RGBA verisini Bitmap belleğine kopyalar. Bu gerçek zero-copy değildir ve bu bridge üzerinden uçtan uca 10-bit/HDR preview iddiası yapılamaz.

Kanıt:
- [Rust Picture.of](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/src/lib.rs#L288-L317)
- [Kotlin Bitmap copy](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/engine/Engine.kt#L32-L44)

Öneri: AHardwareBuffer/Surface interop prototipini mevcut Bitmap yolundan ayrı geliştir; format, stride, color space, fence, lifecycle ve GPU/driver desteğini doğrulamadan fallback'i kaldırma.

### R5 — CPU ve GPU cache bütçeleri tek process bütçesinde birleştirilmemiş (orta)

CPU frame cache Android memory class ile sınırlanıyor. GPU texture pool ise adapter tipine göre ayrı bütçe kullanıyor: discrete GPU 512 MiB, integrated/virtual/other 256 MiB, CPU adapter 128 MiB. Kod yorumları integrated GPU texture'larının sistem belleğini CPU frame cache ile paylaştığını belirtiyor. Bu iki ayrı limit tek bir uygulama working-set bütçesi değildir; decoder buffers, Java heap, native heap, stills, export in-flight buffers ve GPU allocations da vardır. `onTrimMemory` preview monitor/cache'ini temizler; bu tek başına tüm export/decoder çalışma belleğinin global olarak yönetildiğini kanıtlamaz.

Kanıt:
- [CPU cache budget](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-media/src/pool.rs#L744-L804)
- [GPU texture pool budget](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-render/src/gpu.rs#L686-L718)
- [Android memory class ve trim callback](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/CapCraftApplication.kt#L30-L93)

Öneri: mevcut gerçek occupancy/high-water değerlerini expose et; process PSS, app memory class, GPU cache, decoder/export working set ile aynı testte ilişkilendir. Tek global bütçe varsayımı yapma.

### R6 — Slow-event eşikleri frame deadline'dan yüksek (orta)

- Rust preview slow event eşiği 50 ms.
- Export frame slow event eşiği 100 ms.
- 30 FPS hedefinde frame aralığı yaklaşık 33,3 ms; dolayısıyla 33–50 ms preview ve 33–100 ms export frame süreleri gerçek zamanlı akış hedefini kaçırabilir ama bu iki slow-event filtresine girmeyebilir.
- Android playback summary deadline miss sayaçlarını raporluyor; ancak ortalama/maksimum değerler p50/p95/p99 dağılımının yerini tutmaz.

Kanıt:
- [Preview 50 ms eşiği](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-host/src/preview.rs#L423-L480)
- [Export 100 ms eşiği](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-export/src/lib.rs#L2400-L2435)
- [Android deadline counters](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/app/src/main/java/io/github/artcraftandroid/capcraft/ui/editor/EditorScreen.kt#L470-L560)

Öneri: sabit 50/100 ms eşiklerini FPS/frame duration bazlı deadline olaylarıyla tamamla; örnekleri ring buffer'a alıp p50/p90/p95/p99 üret. Her frame'de Logcat'e yazma; özet/trace kullan.

### R7 — NV12 yolu per-frame CPU allocation/copy işini tamamen kaldırmıyor (orta)

GPU output ve staging buffer'ları geri dönüştürülebiliyor. Buna rağmen:
- `collect` mapped staging data'dan `data.to_vec()` ile her frame yeni owned NV12 Vec oluşturuyor.
- `encode_texture_into` her frame 32-byte params uniform buffer ve bind group oluşturuyor; param byte'ları için küçük Vec de materialize ediliyor.
Bu mutlaka darboğaz demek değildir; GPU readback yükü azaltılırken küçük allocation/driver overhead'i kalır. Önce profiler ile ölçülmeli.

Kanıt:
- [NV12 mapped data copy](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-render/src/gpu.rs#L3918-L4013)
- [Per-frame params buffer and bind group](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-render/src/yuv.rs#L291-L365)

### R8 — NV12 hızlandırması tüm export'larda devreye girmez (tasarım sınırı)

NV12 yolu SDR, alpha içermeyen, çift genişlik/yükseklikli ve uygun encoder/adapter kombinasyonuyla sınırlı. Transition frame'leri iki tamamlanmış görüntüyü birleştirmek için senkron RGBA yolunda kalıyor. HDR, alpha ve desteklenmeyen cihazlarda fallback var. Bu doğru bir uyumluluk yaklaşımı; ancak tüm projelerde aynı hızlanma beklentisi oluşturulmamalı.

Kanıt:
- [NV12 eligibility](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/concat-export/src/lib.rs#L2273-L2335)

### R9 — Benchmark kapsamı yalnızca cold/warm startup

Macrobenchmark beş cold-start ve beş warm-start iteration içeriyor. Proje açılışı, engine-ready, ilk preview frame, scrub, playback, timeline complexity ve export senaryoları henüz benchmark akışında yok. Release workflow benchmark Kotlin kaynaklarını derliyor ama fiziksel cihaz `connectedCheck` çalıştırmıyor.

Kanıt:
- [StartupBenchmark.kt](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/src/crates/capcraft-android/android/macrobenchmark/src/main/java/io/github/artcraftandroid/capcraft/benchmark/StartupBenchmark.kt)
- [Release workflow](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/.github/workflows/release.yml)

### R10 — Araştırma notunda revision etiketi eskimiş

`docs/research/android-export-performance.md` gövdesi 2026-12-07 NV12 durumunu anlatırken “Repository revision inspected” alanında `646509...` SHA'sı yazıyor. İncelenen güncel HEAD `cf3794...`. Bu eski referans yeni audit kaydıyla karıştırılmamalı; mevcut rapor bu dosyayı değiştirmeden revision farkını kaydeder.

Kanıt:
- [Eski revision alanı](https://github.com/revan44555/Aurora/blob/cf3794ff9baa42a9a538d37516dc4f4b634e02f4/docs/research/android-export-performance.md#L1-L40)
- [Güncel main HEAD](https://github.com/revan44555/Aurora/commit/cf3794ff9baa42a9a538d37516dc4f4b634e02f4)

## 5. Ölçülmüş sonuç ile teorik hesap ayrımı

NV12 teorik ham frame payload'u piksel başına 1,5 byte; RGBA8 4 byte/pixel. Ham payload farkı yüzde 62,5'tir. Aşağıdaki değerler decimal MB'dir:

| Frame boyutu | RGBA8 ham payload | NV12 ham payload | Teorik azalma |
|---|---:|---:|---:|
| 1920×1080 | 8,294,400 B (8.29 MB) | 3,110,400 B (3.11 MB) | 5,184,000 B (62.5%) |
| 1080×1440 | 6,220,800 B (6.22 MB) | 2,332,800 B (2.33 MB) | 3,888,000 B (62.5%) |
| 3840×2160 | 33,177,600 B (33.18 MB) | 12,441,600 B (12.44 MB) | 20,736,000 B (62.5%) |

Bu, transfer/readback byte sayısı hesabıdır. Gerçek export süresi, FPS, enerji, termal davranış veya cihaz performans kazancı ölçülmüş değildir. CPU ownership copy ve per-frame parameter resource allocations devam ediyor.

## 6. Dış teknik kaynaklar

- Android Macrobenchmark overview: https://developer.android.com/topic/performance/benchmarking/macrobenchmark-overview
- Android Macrobenchmark metrics (StartupTimingMetric ve FrameTimingMetric, p50/p90/p95/p99): https://developer.android.com/topic/performance/benchmarking/macrobenchmark-metrics
- Android MediaCodec `createInputSurface()`: https://developer.android.com/reference/android/media/MediaCodec#createInputSurface()
- Android PowerManager thermal listener/status: https://developer.android.com/reference/android/os/PowerManager
- Android app memory budgets: https://developer.android.com/topic/performance/app-memory-budgets
- wgpu Buffer map/unmap semantics: https://docs.rs/wgpu/latest/wgpu/struct.Buffer.html
- wgpu error-scope semantics: https://docs.rs/wgpu/latest/wgpu/struct.Device.html
- WebGPU spec (texture/buffer copy layouts and mapping): https://www.w3.org/TR/2026/CRD-webgpu-20260512/

Platform research implications:
- Macrobenchmark supports startup and frame timing metrics; export/scrub/project-open require explicit repeatable journeys and fixtures.
- MediaCodec input Surface is a platform-supported alternative to CPU input buffers, but the Surface must be fed by a hardware-accelerated API. This is a separate Android rendering backend/interop project, not an assumed drop-in for the current wgpu renderer.
- wgpu mapped buffers are CPU-accessible only after mapping callback/poll progress; mapped buffers are unavailable to GPU commands until unmapped. The current code follows the map/copy/unmap lifecycle in its normal collect path.

## 7. Öncelikli sonraki adımlar

1. **CI kanıtını geri getir:** mevcut HEAD için gerçek Actions run, job logları ve yeşil check-run olmadan release doğrulaması kapatılmamalı.
2. **Import dayanıklılığı:** blocking read heartbeat/cancellation ve temp-file + atomic rename tasarımını testlerle uygula.
3. **Gerçek benchmark kapsamı:** engine-ready, project-open, first-preview, scrub, playback, long timeline, overlays, import ve export akışları; aynı fiziksel cihazda p50/p90/p95/p99, PSS, CPU, GC, thermal, medya özellikleri ve cache durumunu kaydet.
4. **Memory budget görünürlüğü:** CPU/GPU cache occupancy + high-water, decoder count/buffers ve export in-flight memory'yi aynı process snapshot'ında ölç.
5. **NV12 mikro-optimizasyonu:** mapped readback ownership copy ve params/bind-group allocation maliyetini profiler ile ayır; sadece ölçümde anlamlıysa buffer/object reuse yap.
6. **Frame deadline tabanlı diagnostics:** 30/60 FPS hedeflerine göre slow-event threshold ve percentile telemetry ekle.
7. **Android device matrix:** düşük memory class bir cihaz + güncel orta/üst seviye cihaz; SDR/HDR, odd/even resolution, transitions, cancellation, GPU loss, long export ve background/thermal senaryoları.

## 8. Kabul kriteri

Bir optimizasyon ancak aynı cihaz/OS/build/media/project/power/thermal/cache koşullarında before/after ölçülüp; correctness, output parity, memory stability, cancellation ve fallback testleri geçtikten sonra “iyileştirme” olarak işaretlenir. Bu raporda henüz hiçbir gerçek cihaz hızlanması iddia edilmemektedir.


## 9. Clarification added by remediation research (2026-12-07)

The R6 finding needs one precision note:

- The 50 ms Rust preview slow-event threshold can fail to emit a slow-event sample for a 30 FPS frame that takes 33.3–50 ms. Android playback diagnostics already count frame-deadline misses, so the best fix is to expose deadline-based percentile summaries and correlate them with engine phases—not to duplicate the same counter.
- The 100 ms export slow-event threshold is an offline-export diagnostic heuristic. Offline export is not required to finish each frame within a 30 FPS playback interval. Treating 100 ms as a missed playback deadline would be incorrect. Export should be evaluated using frames/second, media-seconds per wall-second, total duration, encoder/GPU queue wait, stability and thermal behavior.

See [the remediation research](aurora-remediation-research-2026-12-07.md) for the recommended design and acceptance tests.

## 10. Oynatma önizlemesi: decode seviyesi ve governor (2026-12-12)

Kanıt (commit `8824269`, OPPO CPH2565, Adreno 610, 720×1280 HEVC klip, ikinci log):
- 18:56:28'de `sustained_headroom` ile ölçek 0.5 → 0.7 çıktı.
- 18:56:29'da tek kare 436 ms sürdü (`sources_us=423831`, `decode_calls=48`, `source_misses=1`, `moving=true`).
- 18:56:30'da `frame_deadline_pressure` ile ölçek 0.7 → 0.5 indi (pencere ortalaması 59 ms, en büyük motor süresi 444 ms).

Kök neden: ölçek değişimi `covering` boyutunu değiştirir, `level_for` decode seviyesini değiştirir (bu klipte 0.5'te yarım, 0.7'de tam çözünürlük), önbellek ıskalanır ve video en yakın keyframe'den yeniden decode edilir. Governor yalnızca render süresine baktığı için bu maliyeti görmez ve ardından gelen pencereyi yanlış okur.

Bu batch'te yapılanlar:
1. **Oynatılan karede %10 cover toleransı** (`cover_of`, `concat-export/src/preview.rs`). 720×960 bir klip 0.5'te 360×480 seviyesinde decode edilir; tam çözünürlüğün dörtte biri piksel. Duran monitör tam cover'ı korur. Test: `concat-media/src/pool/tests.rs` → `a_moving_cover_a_tenth_short_takes_the_half_level`, ve `concat-export/src/preview.rs` → `a_paused_picture_covers_its_output_and_a_moving_one_a_tenth_less`. Prefetch da aynı bayrağı kullanır, böylece oynatma ile önbellek seviyeleri eşleşir.
2. **Governor yerleşme penceresi** (`PlaybackScale.kt`). Oynatma başlangıcından ve her ölçek değişiminden sonraki ilk pencere karar için kullanılmaz; sayaçlar sıfırlanır. `EditorScreen.kt`'de oynatma döngüsü her başladığında (klip değişimi, yeniden oynatma, ölçek değişimi) `governor.startPlayback()` çağrılır. Bu, eski klipten gelen ölçümün yeni klipte karar vermesini de engeller.

Bilinen sınır: 0.5 ile 0.7 arasındaki geçiş, yarım ve tam seviye farklı olduğu için hâlâ bir catch-up decode üretir. Yerleşme penceresi bu maliyetin governor kararını bozmasını engeller, ama tırmanışın kendisini ücretsiz yapmaz. Sonraki adım: decode seviyesi değişecekse tırmanışı reddetmek ya da önbellekteki daha yüksek seviyeden küçültmeye izin vermek.

Başlangıç ölçeği 0.5 yapılmadı: mevcut tasarım ("iyi cihaz tam çözünürlükte kalsın") bilinçli bir ürün kararı ve bu değişiklik ilk saniyelerde tüm cihazlarda kaliteyi düşürürdü.

Doğrulama durumu:
- Yerel Rust derlemesi yapılamadı: sistemdeki FFmpeg 6.1 yetersiz, proje 7.x API'si kullanıyor (`concat-media/src/encode.rs` hataları bu değişiklikten bağımsız). Değiştirilen hunk'ların `cargo fmt --check` çıktısı temiz.
- Kotlin yerel derlenmedi (Android SDK yok). Testler CI'da çalışacak.
- Cihaz ölçümü henüz yok. Bu değişiklik için hızlanma iddiası yapılmıyor.

## 11. Kalite salınımı: 0.5 ↔ 0.7 (2026-12-13)

Belirti: oynatma sırasında önizleme kalitesi bir an düşüyor, geri geliyor, yine düşüyor.

Kanıt (commit `7472859`, iki log, OPPO CPH2565 / Adreno 610):
- H.264 720×960 klip: 0.7'de bir pencere 9.9–19 fps, 0.5'e düşüş; 30 sn cooldown bitince 0.7'ye tırmanış; 10–12 fps pencereler.
- HEVC 720×1280 klip: 0.5'te 30 fps; `projected_render_ms` 28.6 ile 0.7'ye tırmanış; ilk pencere 1.9 fps (anlık decode 694 ms); sonra 21–29 fps, saniyede 3–7 atlanan kare, governor düşürmedi (ortalama render < 30 ms, bütçe aşım oranı < 0.25).
- 0.7'deki gerçek pencereler 29–35 ms; projeksiyon 28.6 ms: render kısmı tutuyor, ama decode, GC ve bitmap kopyası için pay yok.

Değişiklikler (bu batch, yalnızca Kotlin):
1. Tırmanış projeksiyonu eşiği budget × 0.9'dan budget × 0.7'ye (`CLIMB_PROJECTED_SHARE`). Bu bütçede 0.7'ye tırmanış neredeyse hiç izin verilmez; loglardaki her hatalı tırmanış engellenir.
2. Tekrarlayan başarısız ziyaretlerde cooldown katlanır: 30 → 60 → 120 → 240 sn (`CLIMB_COOLDOWN_MAX_DOUBLINGS = 3`).
3. Atlanan kare oranı ≥ %10 olan pencere düşürür (`DROP_SKIP_RATIO`). Render ortalaması düşük olsa bile takılma yakalanır.
4. Frame-clock diagnostiği yalnızca kaçırılan vsync'i sayar (> 1.5 × yenileme periyodu). Önceki eşik jitter'ı da sayıyordu; sayı yanıltıcıydı.

Testler (`PlaybackScaleGovernorTest`): projeksiyon sınırı (25.1 reddedilir, 22.5 kabul edilir), katlanan cooldown (70 sn'de hâlâ reddedilir, 98 sn'de kabul edilir), atlanan kare düşürme ve %10 altında tutma.

Ödünleşim: bu cihazda 720 yüksekliğindeki kliplerde 0.7 pratikte kullanılmayacak. Kalite 0.5'te sabit kalır; keskinlik düşük ama dalgalanmaz. 0.7 yalnızca gerçekten sürdürülebilir olduğunda gelir.

Bilinen sınırlar: Yarım seviye decode ve sabit ~14 ms taban (kompozit + readback) bu batch'te değişmedi. Kare başına ayırmalar ve vsync'e hizalı sunum sonraki batch'lerde.

Doğrulama durumu: Kotlin yerelde derlenmedi (Android SDK yok); birim testleri CI'da çalışacak. Cihaz ölçümü henüz yok.

## 12. Güncel HEAD doğrulaması ve optimizasyon batch'i (2026-12-13)

- İncelenen HEAD: `015ba5c05855e31bb8338d637425465ce0604998` (`main`). Önceki denetim HEAD'i `cf3794ff` idi; aradaki değişiklikler bu bölümde kod satırlarıyla yeniden doğrulandı.
- Bu batch'in yalnızca kanıtlanabilir ve davranışı koruyan değişiklikleri içerir. Cihaz performansı iddia edilmez.

### 12.1 Önceki bulguların güncel durumu

| Bulgu | Durum (015ba5c) | Güncel kanıt |
|---|---|---|
| R1 CI/release kanıtı | Açık | HEAD'de `Rust regression suites` ve `APK` check-run'ları hâlâ `in_progress` (Release, `workflow_dispatch`, 2026-12-13 05:08Z). Eski `Verify Export Engine` çalıştırmaları (47899995477, 47900580567; 2026-12-07) hâlâ `queued`. `main` için branch protection kapalı (`protected=false`). |
| R2 import heartbeat / tek lane | Kısmen eskimiş | Heartbeat var: 5 sn'de rezervasyon tazeleniyor, 5 sn sessizlikte `media_import.stall` olayı yazılıyor (`Media.kt:79-96`). İptalde stream'ler kapatılıyor (`Media.kt:124-130`). `Threads.mediaIo` tek lane değil, `limitedParallelism(2)` (`Engine.kt:16`). Bloklanmış bir `read` çağrısı hâlâ kendiliğinden kesilemez; bu sınır geçerli. |
| R3 kısmi final dosya | Giderildi | Yazma `AtomicFile.startWrite` / `finishWrite` ile geçici dosyaya yapılıyor (`Media.kt:148, 212`), hata yolunda `failWrite` (`Media.kt:256, 266`), yarım rezervasyonlar `recoverStaleReservations` ile temizleniyor (`Media.kt:308`). |
| R4 16-bit → 8-bit önizleme | Geçerli | `Picture::of` yalnızca yüksek baytı alıyor (`capcraft-android/src/lib.rs:306`). Kalite/doğruluk konusu; bu batch'te değişmedi. |
| R5 cache bütçeleri | Geçerli | Değişmedi. |
| R6 slow-event eşikleri | Geçerli | Önizleme 50 ms (`concat-host/src/preview.rs:276, 354, 454`), export 100 ms (`concat-export/src/lib.rs:2425`). Değişmedi. |
| R7 NV12 kare başı tahsis | Kısmen eskimiş | Params buffer zaten yeniden kullanılıyor (`yuv.rs:333`), params bayt dizisi yığında (Vec yok). Kalan kare başı işler: bind group oluşturma (`yuv.rs:341`) ve `collect` içinde `data.to_vec()` (`gpu.rs:3984`). |
| R8, R9, R10 | Geçerli | Değişmedi. |

Ek olumlu bulgu: shader ve transition geçişlerinin buffer, bind group ve pipeline'ları anahtarlarıyla önbelleğe alınmış (`gpu.rs:2904`, `gpu.rs:3046`); yalnızca ilk kullanımda oluşturuluyor. Önceki denetimde bu yoktu.

### 12.2 Bu batch'te yapılan değişiklik

- `unpack_rows` (`gpu.rs`, tests modülünden önce): RGBA8 readback'te satır kopyalama ve alpha=255 zorlaması tek geçişe indirildi. Alpha, satır kopyalandıktan hemen sonra, satır hâlâ önbellekte iken yazılıyor. Eski yol iki geçiş yapıyordu: önce tüm kopya, sonra tüm çerçevede alpha. HDR (`deep`) yolu aynı yardımcıyı alpha zorlaması olmadan kullanıyor; davranış değişmedi.
- Testler (`gpu/tests.rs`, adaptör gerektirmez): satır dolgusunun atılması ve dolgu baytlarının sızmaması; eski iki geçişli referansla bit düzeyinde eşdeğerlik (1920×9 dolgulu 7680, 6×5, 7×3, 1×1; opaque ve see-through); alpha zorlamasında RGB'nin korunması; boş readback.

### 12.3 Ölçüm sınırı

Yalnızca sandbox CPU'sunda mikro ölçüm: 2 vCPU Intel Xeon 2.30 GHz, `rustc -O -C target-cpu=native`, 1920×1080 RGBA8, dolgu yok (ortak yol), 60 tekrar.

| Yol | Medyan | p10 | p90 |
|---|---:|---:|---:|
| İki geçiş (eski) | 0.988 ms | 0.974 ms | 1.034 ms |
| Tek geçiş (yeni) | 0.854 ms | 0.839 ms | 0.889 ms |

Bu bir host-CPU kanıtıdır. GPU readback'in veya Android cihazın hızlandığını göstermez. Cihazda before/after ölçümü yapılmadığı için cihaz hızlanması iddia edilmiyor (AGENTS.md, "Validation and evidence").

### 12.4 Doğrulama

- `cargo test -p concat-render` (toolchain: stable 1.97, çünkü depo 1.93.1'i sabitliyor ama `static.rust-lang.org` bu ortamda erişilemez): 121 passed, 0 failed, 1 ignored. Adaptör yazılım adaptörü; ağır paritesi testleri varsayılan olarak atlanır.
- `CONCAT_REQUIRE_GPU=1` ile ağır paritesi testleri: sonuç teslim raporunda.
- `cargo clippy -p concat-render --all-targets`: bu batch'in satırlarında uyarı yok; crate'te 7 önceden var olan uyarı.
- `rustfmt --check`: yeni satırlar temiz; `tests.rs` içindeki kalan farklar önceden vardı ve bu batch'te dokunulmadı.
- Kotlin değişmedi. Bu ortamda Android SDK, Gradle ve `kotlinc` yok; derlenmemiş Kotlin değişikliği `main`'e konmadı.
- FFmpeg bağımlı crate'ler (`concat-media` ve üstü) bu ortamda derlenemedi (sistem FFmpeg dev kütüphaneleri yok). Bu crate'lerde değişiklik yok.

### 12.5 Açık kalanlar

- R4: HDR önizleme 8-bit'e indiriliyor. AHardwareBuffer/Surface prototipi ayrı bir proje olarak ele alınmalı.
- R6: 50/100 ms sabit eşikler yerine FPS tabanlı deadline ve p50/p90/p95/p99 telemetrisi.
- R7: `collect` içindeki `data.to_vec()` ve kare başı NV12 bind group'u. Havuzlu bir Vec'in encoder thread'inden geri dönüşü tasarım gerektirir; cihazda profil olmadan yapılmaz.
- R1: Denetim anında check-run'lar tamamlanmamıştı; branch protection kapalı; eski kuyruktaki `Verify Export Engine` çalıştırmaları temizlenmeli (karar depo sahibinde).
- R9: Macrobenchmark yalnızca startup kapsıyor.

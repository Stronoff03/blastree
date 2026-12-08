# Blastree — AST Tabanlı Semantik Diff ve Etki Alanı (Blast Radius) Motoru

**Teknik Mimari ve Uygulama Şartnamesi — Sürüm 1.0 (düzeltilmiş)**

## 0. Doküman Hakkında

Bu doküman, ilk taslak şartnamenin (`semantic_diff_engine_spec.md`) gözden geçirilmiş, hataları düzeltilmiş ve eksikleri tamamlanmış halidir. İngilizce ana metin [`SPEC.md`](SPEC.md)'dir; bu dosya Türkçe kopyadır ve bölüm numaraları ikisinde de aynıdır.

- Rust tipleri, trait'ler, CLI bayrakları ve JSON alan adları İngilizcedir (koddur, çevrilmez).
- "MUST / SHOULD" yerine Türkçe karşılıklar kullanılır: **zorunlu**, **önerilir**, **opsiyonel**.
- Taslaktan yapılan tüm değişiklikler [Ek A](#ek-a-taslak-şartnameden-farklar)'da listelenmiştir.

---

## 1. Vizyon ve Problem

### 1.1. Problem

Geleneksel `git diff` (Myers/Patience satır algoritmaları) kodu program olarak değil düz metin olarak işler. Büyük refactor'larda, otomatik formatlamalarda veya yapay zekâ kodlama ajanlarının ürettiği geniş PR'larda:

- Bir fonksiyonun dosya içinde veya dosyalar arasında taşınması yüzlerce satır silme ve ekleme olarak görünür.
- Yorum, girinti, satır bölme, tırnak/virgül stili ve import sıralaması değişiklikleri gerçek mantık değişikliğini gizler.
- İnceleyici, değişen bir fonksiyonun projenin geri kalanında hangi servisleri, API endpoint'lerini veya testleri etkilediğini tek bakışta göremez.

### 1.2. Hedef

**Blastree**: kodu derleyicinin gördüğü yapısal ağaç (AST) üzerinden karşılaştıran, değişiklikleri anlamına göre sınıflandıran ve her değişikliğin proje genelindeki etki alanını hesaplayan, **%100 deterministik**, yapay zekâ kullanmayan, **Rust + Tree-sitter** tabanlı bir analiz motoru.

Deterministik şu anlama gelir: aynı girdi (aynı repo içeriği, aynı revizyonlar, aynı konfigürasyon) her makinede ve her işletim sisteminde **bayt-bayt aynı** çıktıyı üretir (bkz. §11.1).

### 1.3. Ürün Çıktıları

1. **Yerel CLI aracı (`blastree`):** İki dosya, iki commit veya mevcut çalışma ağacı arasında semantik diff ve etki alanı raporu üretir. Formatlar: Terminal, JSON, Markdown, SARIF 2.1.0.
2. **GitHub Action:** Her PR açıldığında veya güncellendiğinde çalışır; PR'a idempotent (tekrar çalıştığında mevcut yorumu güncelleyen) bir özet yorum basar, **Files Changed** ekranında ilgili satırlara **Check Run Annotation** ekler ve opsiyonel olarak CI kapısı (gate) gibi davranıp merge'ü engelleyebilir.
3. **WebAssembly köprüsü ve tarayıcı eklentisi (Faz 6, opsiyonel):** Aynı Rust çekirdeğinin WebAssembly'ye derlenip kişisel kullanımlık bir Chrome eklentisinin yan panelinde çalıştırılması; yalnızca semantik diff, sunucu yok (§10.8).

### 1.4. Kapsam Dışı (Non-goals)

- Tip denetimi (type checking) yapılmaz; TypeScript derleyicisi veya mypy çalıştırılmaz.
- Kod derlenmez ve **asla çalıştırılmaz**; yalnızca ayrıştırılır (parse).
- Dinamik dispatch (ör. `obj.run()`) kesin olarak çözülmez; bu tür kenarlar `Heuristic` güvenle işaretlenir.
- Dış bağımlılıkların (`node_modules`, site-packages) içi analiz edilmez; yalnızca repo içi kod indekslenir.

---

## 2. Terimler

| Terim | Anlamı |
| :--- | :--- |
| **base / head** | Karşılaştırılan eski ve yeni revizyonlar. PR'da base = hedef dal, head = PR dalının son commit'i. |
| **merge-base** | `git merge-base base head`. Karşılaştırma her zaman `merge-base..head` arasında yapılır (GitHub "Files Changed" ile aynı, üç noktalı diff semantiği). |
| **Sembol (symbol)** | Fonksiyon, metot, sınıf, arayüz/tip tanımı veya dosyanın modül seviyesi kodu (`<module>`). |
| **Nitelikli ad (qualified name)** | Dosya içinde sembolü tekil kılan ad: `PriceCalc.apply`, `outer.inner`, `<module>`. |
| **Değişiklik (change)** | Sembol seviyesinde toplanmış tek bir `SemanticChange` kaydı. |
| **Tohum (seed)** | Etki alanı aramasının başladığı, kategorisi `Behavioral` veya `BreakingApi` olan değişiklik. |
| **Kesin etkilenen** | Tohuma `Exact` veya `SameModule` kenarlarla bağlı çağırıcı. |
| **Olası etkilenen** | Zincirinde en az bir `Heuristic` kenar bulunan çağırıcı. |
| **Giriş noktası (entry point)** | HTTP route, CLI/main, zamanlanmış iş veya paketin dışa açık API'si (bkz. §7.6). |
| **Sarkan referans (dangling reference)** | Head'de hâlâ var olan ama artık var olmayan bir sembolü (silinmiş/taşınmış/yeniden adlandırılmış) gösteren import veya çağrı. |

---

## 3. Sistem Mimarisi ve Veri Akışı

Sistem, gevşek bağlı altı aşamalı bir boru hattıdır:

```text
 ┌──────────────┐   dosya listesi, base/head içerikleri, rename çiftleri
 │ 1. Git Ingest │──────────────────────────────────────────────┐
 └──────────────┘                                               ▼
 ┌────────────────────────────┐   AstArena (base + head)   ┌─────────────────────┐
 │ 2. Parse + Kanonikleştirme │──────────────────────────▶ │ 3. Ağaç Eşleme (4 faz)│
 └────────────────────────────┘                             └─────────┬───────────┘
            │ head ağacının tamamı                                    │ eşleme (mapping)
            ▼                                                         ▼
 ┌────────────────────────────┐   tohumlar    ┌──────────────────────────────────────┐
 │ 5. Çağrı Grafiği + Blast   │◀──────────────│ 4. Aksiyon + Toplama + Sınıflandırma │
 │    Radius + Risk Skoru     │               └──────────────────────────────────────┘
 └─────────────┬──────────────┘
               ▼
 ┌──────────────────────────────────────────────────────────────┐
 │ 6. Raporlama: Terminal / JSON / Markdown / SARIF / Check Run │
 └──────────────────────────────────────────────────────────────┘
```

1. **Git Ingest (`blastree-git`):** merge-base'i hesaplar; değişen dosyaları rename tespitiyle listeler; değişen dosyaların base ve head içeriklerini, ayrıca çağrı grafiği için head ağacındaki tüm desteklenen dosyaların içeriklerini belleğe okur. Dosya politikası (§6.1) burada uygulanır.
2. **Parse ve Kanonikleştirme (`blastree-ast`):** Değişen dosyaların base ve head sürümlerini, ayrıca head'deki değişmemiş dosyaları (bir kez) paralel olarak parse eder ve kanonik IR ağaçları (`AstArena`) üretir.
3. **Ağaç Eşleme (`blastree-diff`):** Dört fazlı eşleme: dosya içi top-down → PR geneli birebir taşıma → dosya içi bottom-up + recovery → PR geneli benzerlik tabanlı taşıma (§6.4).
4. **Aksiyon, Toplama ve Sınıflandırma (`blastree-diff`):** Düğüm seviyesindeki eşlemeden ekleme/silme/güncelleme/taşıma aksiyonlarını türetir, bunları sembol seviyesine toplar ve her değişikliği dört kategoriden birine atar.
5. **Çağrı Grafiği ve Etki Alanı (`blastree-graph`):** Head ağacından güven etiketli çağrı grafiğini kurar, silinen semboller için hayalet düğümler ekler, tohumlardan geriye doğru BFS yürütür ve risk skorunu hesaplar.
6. **Raporlama (`blastree-report` + `blastree-cli`):** Sonucu terminal tablosuna, JSON'a, Markdown PR yorumuna, SARIF 2.1.0'a ve GitHub Check Run annotation'larına dönüştürür.

---

## 4. Rust Workspace ve Crate Mimarisi

### 4.1. Dizin Yapısı

```text
blastree/
├── Cargo.toml                  # Workspace tanımı, ortak bağımlılık sürümleri ve lint'ler
├── rust-toolchain.toml         # stable + rustfmt + clippy
├── action.yml                  # Composite GitHub Action (Faz 5)
├── .github/workflows/          # ci.yml, release.yml
├── docs/
│   └── SPEC.tr.md              # Bu doküman
├── crates/
│   ├── blastree-ast/           # Tree-sitter sarmalayıcı, dil adaptörleri, kanonikleştirme, hash
│   ├── blastree-diff/          # 4 fazlı eşleme, aksiyonlar, toplama, sınıflandırma
│   ├── blastree-graph/         # Modül çözümleme, çağrı grafiği, blast radius, risk skoru
│   ├── blastree-git/           # git CLI arka ucu, dosya okuma, dosya politikası uygulaması
│   ├── blastree-report/        # Terminal, JSON, Markdown, SARIF, annotation payload'ları
│   ├── blastree-engine/        # Orkestrasyon: bellek içi dosyalar → AnalysisReport (G/Ç yok)
│   ├── blastree-cli/           # `blastree` binary'si; entegrasyon testleri: tests/
│   └── blastree-wasm/          # (Faz 6) wasm-bindgen dışa aktarım katmanı
├── extension/                  # (Faz 6) Manifest V3 tarayıcı eklentisi; testleri: extension/test/
├── scripts/                    # install.sh (Action), build-extension.mjs (WASM derlemesi)
└── tests/
    └── fixtures/               # Test verisi (kod değil): senaryo repoları ve dosya çiftleri
```

> **Not:** Cargo, workspace kökündeki `tests/` klasörünü derlemez (kök bir paket değildir). Bu yüzden entegrasyon ve snapshot testleri `crates/blastree-cli/tests/` (ve ilgili crate'lerin kendi `tests/` klasörleri) altında yaşar; kökteki `tests/fixtures/` yalnızca veri içerir.

### 4.2. Crate Sorumlulukları ve Bağımlılıklar

| Crate | Sorumluluk | Başlıca bağımlılıklar | WASM uyumlu |
| :--- | :--- | :--- | :--- |
| `blastree-ast` | Dil seçimi, parse, IR inşası, kanonikleştirme, Merkle hash, sembol/referans/imza çıkarımı, dosya politikası (saf fonksiyonlar) | `tree-sitter`, `tree-sitter-typescript`, `tree-sitter-javascript`, `tree-sitter-python`, `blake3`, `serde` | Evet* |
| `blastree-diff` | Eşleme, aksiyon türetme, sembol toplama, sınıflandırma, satır atfı | `blastree-ast`, `similar`, `blake3`, `serde` | Evet* |
| `blastree-graph` | Modül çözümleme, `EdgeConfidence` etiketli graf, hayalet düğümler, reverse BFS, risk skoru | `blastree-ast`, `blastree-diff`, `globset`, `serde`, `serde_json`, `rayon` (opsiyonel `parallel` özelliği) | Evet* (`--no-default-features`) |
| `blastree-git` | git CLI çağrıları, merge-base, rename tespiti, içerik okuma, çalışma ağacı modu | `globset` (+ `std::process`) | Hayır |
| `blastree-report` | Terminal, JSON, Markdown, SARIF 2.1.0, Check Run annotation payload'ları | `blastree-ast`, `blastree-diff`, `blastree-graph`, `serde`, `serde_json` | Evet |
| `blastree-engine` | Orkestrasyon: dosya politikası, parse, diff, graf, istatistik → `AnalysisReport`; dosya sistemine dokunmaz | `blastree-ast`, `blastree-diff`, `blastree-graph`, `blastree-report`, `similar` (satır sayımı), `rayon` (opsiyonel `parallel` özelliği) | Evet* (`--no-default-features`) |
| `blastree-cli` | `clap` arayüzü, konfigürasyon, git anlık görüntüsünden motor girdisi, GitHub API, exit code yönetimi | Tüm crate'ler (`blastree-engine` `parallel` ile), `clap`, `toml`, `serde`, `serde_json`, `ureq` (rustls + ring, webpki kökleri) | Hayır |
| `blastree-wasm` | Tarayıcı eklentisi için JSON giriş/çıkışlı bağlayıcı arayüz (`analyze`, `analyzable`, `version`) | `blastree-engine` (paralelsiz), `blastree-report`, `serde`, `serde_json`, `wasm-bindgen` | Evet* |

\* Tree-sitter çekirdeği ve gramerleri C kodudur. `wasm32-unknown-unknown` hedefine derlenmeleri clang + wasm hedefi gerektirir. Faz 6 spike'ı bunu doğruladı. Tree-sitter çekirdeği bu hedefte kendi küçük libc alt kümesini derler; gramer crate'lerinin `build.rs` dosyaları ise `<stdlib.h>` başlığını bulamaz. `scripts/build-extension.mjs` bu yüzden `tree-sitter-language` crate'inin `wasm/include` başlıklarını `CFLAGS_wasm32_unknown_unknown` ile ekler. Ortaya çıkan modülde çözülmemiş C sembolü kalmaz; yalnızca wasm-bindgen içe aktarımları bulunur.

**Teknoloji kararları (taslaktan farklı):**

- **git CLI** (`git2`/`gix` yerine): C bağımlılığı yok, GitHub runner'larında hazır, rename semantiği GitHub ile aynı. `GitBackend` trait'i arkasında soyutlanır; ileride `gix`'e geçmek mümkün kalır.
- **`ureq`** (`octocrab` + `tokio` yerine): Action modunda toplam birkaç API çağrısı yapılır; async runtime gereksizdir ve binary küçülür.
- **Düz `std::fmt`** (`handlebars` yerine): Şablon motoru olmadan deterministik ve snapshot testine uygun Markdown üretimi.

### 4.3. Mimari Kurallar (zorunlu)

1. `blastree-ast`, `blastree-diff`, `blastree-graph`, `blastree-report` ve `blastree-engine` **asla** dosya sistemine (`std::fs`), ağa veya ortam değişkenlerine erişmez; tüm girdileri bellek içi (`&str` / `&[u8]` / yapılandırma struct'ları) alır. Dosya taraması ve `.gitignore` işleme `blastree-git`'in işidir.
2. `blastree-graph` ve `blastree-engine` içindeki `rayon` paralelliği `parallel` özelliği arkasındadır. Workspace bağımlılıkları bu crate'leri varsayılan özellikler olmadan listeler; CLI `parallel`'i açar, WASM derlemesi kapalı tutar.
3. Bağımlılık yönü döngüsüzdür: `ast ← diff ← graph ← report ← engine ← cli, wasm` ve `git ← cli`.
4. Her crate kendi seçenek struct'ını tanımlar (`DiffOptions`, `GraphOptions`, `ReportOptions`); `.blastree.toml` yalnızca `blastree-cli`'de okunur ve bu struct'lara eşlenir.
5. §11.1'deki determinizm kuralları tüm crate'ler için bağlayıcıdır.

---

## 5. Veri Modelleri ve Trait Sözleşmeleri

### 5.1. Normalize Edilmiş AST Ara Temsili (`blastree-ast`)

Tree-sitter ağaçları kaynak metne ve kendi bellek yapısına bağlıdır; karşılaştırma için ek metadata gerekir. Bu yüzden arena tabanlı (indeks referanslı) bir IR kullanılır.

```rust
pub type NodeId = u32;
pub type Hash32 = [u8; 32];

/// 1 tabanlı satır, 0 tabanlı bayt sütunu. Raporlarda satır+sütun kullanılır.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start_byte: u32,
    pub end_byte: u32,
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticRole {
    Module,
    FunctionDef,
    MethodDef,
    ClassOrStructDef,
    InterfaceOrTraitDef,
    TypeAliasDef,
    ImportDecl,
    ExportDecl,
    CallExpr,
    ControlFlow,    // if, match/switch, for, while, try/catch, ternary
    ReturnOrThrow,  // return, throw/raise, yield
    Literal,
    TypeAnnotation,
    Other,
}

#[derive(Debug, Clone)]
pub struct IrNode {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,          // Yalnızca hash'e giren (semantik) çocuklar
    pub kind: &'static str,             // Kanonik tür adı (tree-sitter türü veya takma adı)
    pub field: Option<&'static str>,    // Ebeveyndeki tree-sitter alan adı (ör. "condition")
    pub is_named: bool,                 // Tree-sitter isimli düğümü mü (anonim token'lar: `+`, `async`...)
    pub role: SemanticRole,
    pub label: Option<String>,          // Yalnızca yaprak/atomik düğümlerde: kanonik token
    pub subtree_hash: Hash32,           // Blake3 Merkle hash (§6.3)
    pub height: u32,                    // Yaprak = 1
    pub size: u32,                      // Kendisi dahil alt ağaçtaki düğüm sayısı
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct AstArena {
    pub file_path: String,              // Repo köküne göre, '/' ayraçlı
    pub language: LanguageId,
    pub source: std::sync::Arc<str>,
    pub root: NodeId,
    pub nodes: Vec<IrNode>,             // Ön-sıra (pre-order) dizilimi; NodeId = indeks
    pub trivia: Vec<Trivia>,            // Yorumlar ve docstring'ler (hash dışı kozmetik kanal)
    pub parse_errors: Vec<Span>,        // ERROR / MISSING düğümleri
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageId { TypeScript, Tsx, JavaScript, Python, Go, Rust }

#[derive(Debug, Clone)]
pub struct Trivia { pub kind: TriviaKind, pub span: Span }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriviaKind { Comment, Docstring }
```

Taslağa göre değişiklikler: düğüm başına `normalized_text: String` yerine yalnızca yapraklarda `label` (iç düğümlerde metin saklamak O(n²) bellek demektir); `field`, `size` ve sütunlu `Span` eklendi; tree-sitter boşluk düğümü üretmediği için `Whitespace` rolü kaldırıldı; yorum ve docstring'ler `trivia` kanalına alındı; `kind` ve `field` `&'static str` olarak tutulur. Tree-sitter 0.27 bu adları ağacın ömrüne bağladığı için her gramerin tür ve alan adı tablosu süreç başına bir kez `'static` kopyaya alınır (birkaç yüz kısa metin; bellek sınırlı ve sabittir).

Giriş noktası `parse_source(file_path, language, source, &ParseOptions) -> Result<ParsedFile, ParseError>` fonksiyonudur. `ParsedFile` arena'yı, tanımları, referansları ve giriş noktası ipuçlarını birlikte taşır. `ParseOptions` iki limit içerir: `max_nodes` (varsayılan 50.000, aşılırsa `ParseError::NodeLimit`) ve `max_depth` (varsayılan 1.500 iç içe düğüm, aşılırsa `ParseError::TooDeep`). Derinlik limiti, sonraki fazlardaki ağaç algoritmalarının aşırı iç içe (çoğunlukla üretilmiş) dosyalarda yığın taşmasına düşmesini önler; her iki hata da dosyayı `node_limit` nedeniyle satır bazlı özete düşürür (§6.1).

### 5.2. Semboller ve Referanslar

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolDef {
    pub qualified_name: String,       // "PriceCalc.apply", "outer.inner", "<module>"
    pub name: String,                 // Son segment: "apply"
    pub role: SemanticRole,
    pub node: NodeId,
    pub is_exported: bool,
    pub export_names: Vec<String>,    // Dışa açıldığı adlar: "default", "b" (export { a as b })
    pub signature: Option<Signature>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", content = "name")]
pub enum ImportedName {
    Named(String),   // import { a } / from m import a
    Default,         // import a from "m" / import { default as a } / export { default as a } from "m"
    Namespace,       // import * as ns / import pkg.mod as m / require("m") / from m import *
    SideEffect,      // import "./polyfill"
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum ReferenceKind {
    Import { module: String, imported: ImportedName, local: String },
    ReExport { module: String, imported: ImportedName, exported: String },
    Call { qualifier: Option<String> },   // `service.process()` için Some("service")
    New { qualifier: Option<String> },    // `new Foo()`
    JsxElement { qualifier: Option<String> }, // `<PriceTag />`; `<Ui.Button />` için Some("Ui")
    Decorator { qualifier: Option<String> },  // `@cache`; `@app.get("/x")` için Some("app")
    ValueRef,                             // Değer olarak geçilen ad: `app.get("/x", handler)`
    Extends,                              // `class A extends B` / `class A(B)`
    TypeRef { qualifier: Option<String> }, // tip konumundaki bir tip adı (TS, Python açıklamaları, Go): `x: Order`; `ns.Order` için Some("ns")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolReference {
    pub from_symbol: String,   // Referansı içeren sembolün nitelikli adı; modül seviyesi için "<module>"
    pub target: String,        // Yazıldığı haliyle hedef adın son segmenti
    pub kind: ReferenceKind,
    pub span: Span,
}
```

Import referanslarında `target` içe aktarılan addır: `default`, isim alanı için `*`, yan etkili import için boş metin. Küçük harfle başlayan, niteleyicisiz JSX etiketleri (`<div>`) yerleşik HTML öğeleridir ve referans üretmez. Python'da bir dekoratörün kendi çağrısı (`@app.get("/x")`) yalnızca `Decorator` olarak raporlanır, ayrıca `Call` olarak raporlanmaz.

### 5.3. İmza Modeli

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub params: Vec<Param>,
    pub return_type: Option<String>,   // Mesajlar için tip metni (TS / Python annotation)
    pub return_type_hash: Option<Hash32>, // Tipin alt ağaç hash'i; metin yerine bu karşılaştırılır
    pub is_async: bool,
    pub is_generator: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    pub optional: bool,                // `?` veya default değer var
    pub type_text: Option<String>,
    pub type_hash: Option<Hash32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    Positional,       // TS/JS parametreleri; Python'da hem konumsal hem keyword verilebilen
    PositionalOnly,   // Python: `/` öncesi
    KeywordOnly,      // Python: `*` veya `*args` sonrası
    Rest,             // TS `...args`, Python `*args`
    KeywordRest,      // Python `**kwargs`
}
```

Kanonik tip metni, annotation'ın kaynak metninden biçimlendirme atılarak elde edilir: tüm boşluklar silinir, yalnızca iki kelime karakteri arasında tek boşluk kalır (`Array< string >` → `Array<string>`, `keyof  T` → `keyof T`). TS overload kümelerinde (`function f(a: string): string;` + gövdeli uygulama) tek sembol üretilir ve uygulamanın imzası kullanılır. Python'da iç içe bir fonksiyondaki `yield` dış fonksiyonu generator yapmaz.

### 5.4. Dil Adaptörü (`LanguageAdapter`)

Yeni bir dil eklemek için çekirdek motor değiştirilmez; yalnızca bu trait implemente edilir. Tree-sitter düğümüne erişen metotlar yalnızca IR inşası sırasında çağrılır; geri kalanlar IR üzerinde çalışır (test edilebilirlik ve WASM için).

```rust
pub enum NodeTreatment {
    Keep,      // Normal düğüm
    Drop,      // Anlamsız ayraç token'ı: `,` `;` `(` `)` `{` `}` `[` `]` ...
    Unwrap,    // Tek çocuğuyla değiştirilir: gereksiz gruplama parantezi
    UnwrapField(&'static str), // Bu alandaki çocuğuyla değiştirilir, gerisi atılır: `[]T{T{}}` -> `[]T{{}}`
    Atomic,    // Alt ağacı tek yaprağa indirgenir: string, sayı, regex
    Trivia,    // Hash dışı kozmetik kanal: yorum, docstring
}

pub struct AtomicLeaf { pub kind: &'static str, pub label: String }

/// Eşdeğer iki yazımı aynı ağaca getiren sentetik sarmalayıcılar (ör. `x => x`).
pub struct SyntheticWrap {
    pub layers: &'static [(&'static str, Option<&'static str>)], // Dıştan içe: (tür, alan adı)
    pub inner_field: Option<&'static str>,                     // Sarılan düğümün alan adı
}

/// Hash'te sırası önemsiz olan çocuklar.
pub enum Unordered { No, All, Field(&'static str) }

pub trait LanguageAdapter: Send + Sync {
    fn language(&self) -> LanguageId;
    fn tree_sitter_language(&self) -> tree_sitter::Language;

    // --- IR inşası sırasında (tree-sitter düğümü üzerinde) ---
    fn treatment(&self, node: &tree_sitter::Node, source: &[u8]) -> NodeTreatment;
    /// Hash için kanonik tür adı (ör. Python `expression_list` -> `tuple`). `kind` düğümün kendi türüdür.
    fn canonical_kind(&self, kind: &'static str) -> &'static str { kind }
    /// Atomic düğümün kanonik türü ve etiketi (tırnak, kaçış dizisi, sayı tabanı...).
    fn atomic_leaf(&self, node: &tree_sitter::Node, kind: &'static str, raw: &str, source: &[u8]) -> AtomicLeaf;
    /// Sıradan yaprak token'ın kanonik etiketi (ör. Python string öneki).
    fn leaf_label(&self, node: &tree_sitter::Node, raw: &str) -> String { raw.to_string() }
    fn synthetic_wrap(&self, node: &tree_sitter::Node, field: Option<&str>) -> Option<SyntheticWrap> { None }
    fn unordered_children(&self, kind: &str) -> Unordered { Unordered::No }
    fn classify_role(&self, node: &tree_sitter::Node) -> SemanticRole;

    // --- IR üzerinde ---
    fn extract_definitions(&self, arena: &AstArena) -> Vec<SymbolDef>;
    /// `defs`, her referansın `from_symbol`'ünü (onu içeren en içteki tanım) bulmak için gerekir.
    fn extract_references(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<SymbolReference>;
    fn entry_point_hints(&self, arena: &AstArena, defs: &[SymbolDef]) -> Vec<EntryPointHint>;
}
```

`is_exported`, imza ve docstring tespiti `extract_definitions` içinde yapılır, çünkü dosya bağlamı gerektirir (ör. Python `__all__`, TS `export { a as b }` listeleri). Uzantıdan dil seçimi adaptörde değil, dosya politikasında (`language_for_path`, §6.1) yapılır; böylece TS ve TSX aynı adaptör tipini paylaşır.

Giriş noktası ipuçları dile özgü kalıplardan çıkarıldığı için `EntryPointKind` ve `EntryPointHint` `blastree-ast`'te tanımlanır; `blastree-graph` bunları kullanır (§5.6, §7.6):

```rust
pub struct EntryPointHint {
    pub kind: EntryPointKind,
    pub symbol: String,     // Bu dosyadaki nitelikli ad veya import ile bağlanmış yerel ad
    pub line: u32,
    pub evidence: String,   // Ör. "@app.get", "app.get('/users')"
}
```

### 5.5. Diff Modelleri (`blastree-diff`)

```rust
/// Düşükten yükseğe sıralıdır; bir değişikliğin kategorisi, kurallarının maksimumudur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeCategory {
    Cosmetic,      // Yorum, biçim, eşdeğer yazım, import sırası, docstring
    Structural,    // Taşıma, yerel yeniden adlandırma, yalnızca tip annotation'ı (export dışı)
    Behavioral,    // Koşul, döngü, çağrı, literal, dönüş/hata akışı, yeni kod
    BreakingApi,   // Dışa açık API'yi kıran değişiklik (§6.7, §6.8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditAction {
    Inserted,
    Deleted,
    Updated,
    Renamed,
    Moved,
    MovedAndUpdated,
    CrossFileMoved,
    CrossFileMovedAndUpdated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    ConditionChanged,
    OperatorChanged,          // Operatör veya anahtar kelime token'ı: `>` -> `>=`, `let` -> `const`
    CallChanged,
    LiteralChanged,
    ReturnOrThrowChanged,
    ExpressionChanged,        // Diğer değişen ifadeler
    StatementInserted,
    StatementDeleted,
    StatementMoved,           // Sıra değişikliği veya başka bloğa taşınma
    SignatureChanged,
    ExportRemoved,
    ExportChanged,            // Export listesi / re-export değişti, export kaldırılmadı
    ImportChanged,            // Import eklendi, silindi, değişti veya sırası değişti
    LocalRename,
    TypeAnnotationChanged,
    DanglingReference,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: EvidenceKind,
    pub category: ChangeCategory,     // Bu kanıtın değişikliğe katkı yaptığı kategori
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub detail: String,               // Ör. "`>` -> `>=`"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineRange { pub start: u32, pub end: u32 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticChange {
    pub id: String,                        // Kararlı parmak izi (§6.6)
    pub file_path: String,                 // Head yolu (silinmişse base yolu)
    pub old_file_path: Option<String>,     // Dosya rename'i veya CrossFileMoved kaynağı
    pub symbol: Option<String>,            // Head'deki nitelikli ad
    pub old_symbol: Option<String>,        // Renamed / farklı ise base'deki nitelikli ad
    pub role: SemanticRole,
    pub action: EditAction,
    pub category: ChangeCategory,
    pub is_exported: bool,
    pub old_span: Option<LineRange>,
    pub new_span: Option<LineRange>,
    pub evidence: Vec<Evidence>,           // En fazla 20 kayıt; fazlası `evidence_truncated`
    pub evidence_truncated: u32,
    pub summary: String,
}

/// PR'daki bir dosya: base ve head sürümleri. Git rename'i tek çifttir;
/// eklenen dosyada `old`, silinen dosyada `new` yoktur.
pub struct FilePair<'a> { pub old: Option<&'a ParsedFile>, pub new: Option<&'a ParsedFile> }

pub struct LineStats { pub semantic: u32, pub structural: u32, pub cosmetic: u32 } // total(), noise_ratio_percent()
pub struct FileLineStats { pub file_path: String, pub old_file_path: Option<String>, pub lines: LineStats }

pub struct DiffResult {
    pub changes: Vec<SemanticChange>,   // (yol, satır, sembol, id) sırasıyla
    pub files: Vec<FileLineStats>,      // Girdi sırasıyla
    pub lines: LineStats,               // Toplam
}

/// Eşikler tamsayı yüzde olarak tutulur (deterministik karşılaştırma).
pub struct DiffOptions {
    pub min_height: u32,                // 2
    pub dice_min_percent: u32,          // 50
    pub rename_dice_min_percent: u32,   // 75
    pub bag_same_name_min_percent: u32, // 30
    pub bag_min_percent: u32,           // 75
    pub max_evidence: usize,            // 20
}

pub fn diff_files(pairs: &[FilePair<'_>], options: &DiffOptions) -> DiffResult;
```

Faz 2'de `blastree-diff` yalnızca PR'daki dosyaları görür. Proje genelinde bilgi gerektiren iki karar Faz 3'te `blastree-graph` tarafından yükseltilir: başka dosyaya taşınan export edilmiş sembol (eski yoldan import eden varsa `BreakingApi`) ve başka dosyalardan referans verilen silinmiş sembol (sarkan referans). `blastree-diff` bunları geçici olarak `Structural` raporlar; aynı dosya içindeki sarkan referansları ise kendisi bulur.

### 5.6. Graf ve Etki Alanı Modelleri (`blastree-graph`)

```rust
/// Düşükten yükseğe sıralıdır: `Heuristic < SameModule < Exact`.
/// Bir zincirin güveni, kenarlarının `min()` değeridir (en zayıf halka).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeConfidence {
    Heuristic,     // Tipi bilinmeyen nesne üzerinden çağrı, çok adaylı eşleşme
    SameModule,    // Dolaylı yolla çözümlenmiş hedef (barrel re-export, kalıtım, alias geri düşüşü)
    Exact,         // Aynı dosya içi tanım veya doğrudan çözümlenmiş açık import
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SymbolKey { pub file_path: String, pub qualified_name: String }

/// `blastree-ast`'te tanımlıdır (§5.4), burada kullanılır.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryPointKind { HttpRoute, Main, ScheduledJob, PublicPackageExport, Configured }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastRadiusItem {
    pub symbol: SymbolKey,
    pub line: u32,                          // Etkilenen sembolün tanım satırı
    pub hop_distance: u32,                  // Değişen sembolden kaç çağrı uzakta (>= 1)
    pub confidence: EdgeConfidence,         // Zincir boyunca en düşük kenar güveni
    pub entry_point: Option<EntryPointKind>,
    pub is_test_file: bool,
    pub call_chain: Vec<String>,            // Ör. ["checkoutHandler", "applyPromo", "calculateTax"]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastRadius {
    pub change_id: String,
    pub changed_symbol: SymbolKey,
    pub entry_point: Option<EntryPointKind>, // Değişen sembolün kendisi giriş noktasıysa
    pub definite: Vec<BlastRadiusItem>,     // Exact / SameModule
    pub possible: Vec<BlastRadiusItem>,     // Heuristic
    pub dangling_references: Vec<Location>, // §7.4
}

/// `line` ve `col` 1 tabanlıdır (SARIF ile aynı).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location { pub file_path: String, pub line: u32, pub col: u32 }

/// Risk skorunun bir kalemi (§7.7). `points` test kapsamı indirimi ve 100 tavanı için negatiftir.
pub struct RiskTerm { pub kind: RiskTermKind, pub count: u32, pub points: i32 }
pub enum RiskTermKind {
    BreakingChange, BehavioralChange, DirectCaller, IndirectCaller,
    PossibleDirectCaller, PossibleIndirectCaller, EntryPoint, TestCoverage, Cap,
}
```

**Giriş ve çıkış.** `blastree-graph` dosya sistemine dokunmaz; her şeyi bellekte alır:

```rust
pub struct GraphInput<'a> {
    pub head: &'a [&'a ParsedFile],      // head ağacındaki tüm desteklenen kaynak dosyalar
    pub base: &'a [&'a ParsedFile],      // PR'ın değiştirdiği/sildiği dosyaların base sürümleri
    pub project_files: &'a BTreeMap<String, String>, // package.json, pnpm-workspace.yaml, tsconfig.json, jsconfig.json, go.mod (head)
}

pub struct GraphOptions {
    pub max_depth: u32,                  // 5
    pub heuristic_candidate_limit: usize,// 5
    pub stoplist_extra: Vec<String>,
    pub test_patterns: Option<Vec<String>>,   // None: §7.6 varsayılanları
    pub entry_points: EntryPointConfig,       // files / decorators / call_patterns
    pub tsconfig: Option<String>,             // None: her dosyanın üstündeki en yakın tsconfig.json (yoksa jsconfig.json)
    pub python_source_roots: Option<Vec<String>>, // None: kök + (varsa) src
}

pub struct GraphResult {
    pub changes: Vec<SemanticChange>,    // §7.4 yükseltmeleri uygulanmış, yeniden sıralanmış, yeni kimlikli
    pub blast_radius: Vec<BlastRadius>,  // tohum başına bir kayıt, değişiklik sırasıyla
    pub dangling: Vec<DanglingGroup>,    // head'in hâlâ başvurduğu tüm base-only semboller
    pub risk: RiskAssessment,
    pub unresolved_dynamic_calls: u32,
    pub unresolved_imports: u32,         // hiçbir dosyaya çözülmeyen göreli import'lar
    pub warnings: Vec<String>,
}

pub fn build_graph(input: &GraphInput, options: &GraphOptions) -> Result<CallGraph, GraphError>;
pub fn analyze(input: &GraphInput, diff: &DiffResult, options: &GraphOptions) -> Result<GraphResult, GraphError>;
pub fn risk_score(inputs: &RiskInputs) -> RiskAssessment; // §7.7, saf fonksiyon
```

Kategori kimliğe dahil olduğu için (§6.6), kategorisi yükseltilen değişikliklerin kimlikleri `blastree_diff::finalize_changes` ile yeniden hesaplanır. `GraphError` yalnızca geçersiz bir test veya giriş noktası glob'u için döner.

### 5.7. Üst Düzey Rapor Modeli (JSON şema v1)

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub schema_version: u32,              // = 1
    pub tool_version: String,
    pub base: RevisionInfo,               // { requested: "main", sha: "<merge-base sha>" }
    pub head: RevisionInfo,               // { requested: "HEAD", sha: "..." } veya working tree
    pub stats: Stats,
    pub changes: Vec<SemanticChange>,     // (file_path, satır, symbol, id) sırasıyla
    pub blast_radius: Vec<BlastRadius>,   // Her Behavioral/BreakingApi değişiklik için bir kayıt
    pub dangling: Vec<DanglingGroup>,     // Head'in hâlâ kullandığı, yalnızca base'de olan semboller (§7.4)
    pub risk: RiskAssessment,
    pub non_ast_files: Vec<NonAstFile>,   // Desteklenmeyen / hariç tutulan / fallback dosyalar, yola göre sıralı
    pub warnings: Vec<Warning>,           // Parse hatası, tsconfig okunamadı...; (dosya, mesaj) sıralı
}

pub struct RevisionInfo {
    pub requested: String,                // Kullanıcının verdiği ad; çalışma ağacı için "WORKING_TREE"
    pub sha: Option<String>,              // base: merge-base SHA'sı; çalışma ağacında head için null
}

pub struct Warning {
    pub file_path: Option<String>,        // Dosyaya bağlı olmayan uyarılarda null
    pub message: String,
}

pub struct Stats {
    pub files_changed: u32,
    pub files_analyzed: u32,
    pub lines_added: u32,
    pub lines_deleted: u32,
    pub lines_cosmetic: u32,
    pub lines_structural: u32,
    pub lines_semantic: u32,
    pub noise_ratio_percent: u8,          // (cosmetic + structural) / toplam, aşağı yuvarlanır
    pub changes_by_category: CategoryCounts, // { breaking_api, behavioral, structural, cosmetic }
    pub unresolved_dynamic_calls: u32,
    pub unresolved_imports: u32,          // Hiçbir dosyaya çözülemeyen göreli importlar
}

pub struct RiskAssessment {
    pub score: u8,                        // 0–100
    pub band: RiskBand,                   // low | medium | high
    pub breakdown: Vec<RiskTerm>,         // Her puan kaleminin açıklaması
}

pub struct NonAstFile {
    pub path: String,                     // Head yolu (silinen dosyada base yolu)
    pub old_path: Option<String>,         // Yeniden adlandırmada base yolu
    pub reason: NonAstReason,             // unsupported_language | excluded | too_large | binary
                                          // | non_utf8 | node_limit | parse_errors
    pub lines_added: u32,
    pub lines_deleted: u32,
}
```

`files_changed` git'in değişen dosya sayısıdır (rename tek dosya); `files_analyzed` bunlardan AST üzerinde analiz edilenlerdir. `lines_added`/`lines_deleted` her değişen dosya için `similar` (Myers) satır farkıyla sayılır; binary dosyalarda 0'dır. `lines_cosmetic`/`lines_structural`/`lines_semantic` yalnızca AST ile analiz edilen dosyaları kapsar (§6.9).

JSON'da enum değerleri `snake_case` yazılır (ör. `"category": "breaking_api"`). Şemada geriye uyumsuz her değişiklik `schema_version`'ı artırır.

---

## 6. Çekirdek Algoritmalar

### 6.1. Dosya Politikası ve Ön İşleme

Her değişen dosya için sırasıyla:

1. **Hariç tutma (yol):** Varsayılan liste + `analysis.exclude`:
   - Kilit dosyaları: `package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `Cargo.lock`, `poetry.lock`, `Pipfile.lock`, `uv.lock`, `go.sum`
   - Üretilmiş/minify: `*.min.js`, `*.min.css`, `*.map`, `*.pb.go`, `*_pb2.py`, `*_pb2_grpc.py`
   - Dizinler: `node_modules/`, `dist/`, `build/`, `vendor/`, `.venv/`, `__generated__/`
   - `.gitattributes` içinde `linguist-generated` veya `linguist-vendored` işaretli yollar
2. **Boyut:** `> analysis.max_file_bytes` (varsayılan 1 MiB) → `too_large`.
3. **Binary:** İlk 8000 baytta NUL baytı → `binary` (git ile aynı kural).
4. **Üretilmiş içerik:** İlk 5 satırda `@generated` işareti ya da paket bildiriminden (package clause) önce Go'nun `// Code generated ... DO NOT EDIT.` satırı (lisans başlıkları önce geldiği için ilk 200 satırda aranır) → `excluded`.
5. **Kodlama:** Başta UTF-8 BOM varsa atılır; geçersiz UTF-8 → `non_utf8`.
6. **Dil seçimi (uzantıya göre):**

| Uzantı | Gramer |
| :--- | :--- |
| `.ts`, `.mts`, `.cts`, `.d.ts` | `tree-sitter-typescript` → `LANGUAGE_TYPESCRIPT` |
| `.tsx` | `tree-sitter-typescript` → `LANGUAGE_TSX` |
| `.js`, `.jsx`, `.mjs`, `.cjs` | `tree-sitter-javascript` |
| `.py`, `.pyi` | `tree-sitter-python` |
| `.go` | `tree-sitter-go` |
| `.rs` | `tree-sitter-rust` |

Eşleşmeyenler → `unsupported_language`. Bu adımlardan elenen dosyalar sessizce atlanmaz; raporun "AST dışı dosyalar" bölümünde satır istatistikleriyle listelenir.

7. **Parse hataları:** Tree-sitter hata toleranslıdır ve `ERROR`/`MISSING` düğümleri üretir. Hata düğümleri IR düğümlerinin %5'ini aşarsa dosya `parse_errors` nedeniyle satır bazlı özete düşer; aksi halde analiz sürer ve dosyaya bağlı bir uyarı eklenir (yalnızca head tarafı için).
8. **Düğüm limiti:** IR düğüm sayısı `analysis.max_nodes`'u (varsayılan 50.000) aşan veya 1.500'den derin iç içe yapı içeren dosyalar satır bazlı özete düşer (`node_limit`). Parse edilemedikleri için çağrı grafiğine de girmezler; bu dosyalara giden kenarlar eksik kalır.
9. **İki taraf birlikte:** Değişen bir dosyanın base veya head tarafı yukarıdaki adımlardan birinde elenirse dosya bütünüyle AST dışıdır (neden, önce head tarafından alınır). Elenmeyen ve parse edilen taraf yine de çağrı grafiğine girer. Değişmemiş head dosyaları aynı politikadan geçer; elenenler sessizce grafiğin dışında kalır.

> **Zaman sınırı yoktur.** Süre tabanlı kesmeler makineden makineye farklı çıktı üretir ve determinizmi bozar; yalnızca bayt ve düğüm sayısı limitleri kullanılır.

### 6.2. IR İnşası ve Eşdeğer Yazım Kanonikleştirme

IR, tree-sitter ağacı üzerinde ön-sıra (pre-order) yürüyüşle kurulur. Her düğüme `LanguageAdapter::treatment` uygulanır:

**a) `Trivia` — hash dışı kozmetik kanal**
- Tüm yorumlar.
- Python docstring'leri: modülün, sınıfın veya fonksiyonun gövdesindeki **ilk** ifade, tek başına bir string literal ise (`expression_statement > string`). Docstring Python'da string ifadesidir, yorum değildir; bu kural olmadan docstring değişikliği yanlışlıkla `Behavioral` sayılırdı.

**b) `Drop` — anlamsız ayraçlar**
- Anonim ayraç token'ları: `,` `;` `(` `)` `[` `]` `{` `}` ve dile göre benzerleri. Yapı bilgisi zaten ebeveyn düğümün türünde (`arguments`, `array`, `object`, `tuple`...) taşındığı için bu token'ları atmak güvenlidir. Böylece trailing comma ve noktalı virgül/ASI farkları kendiliğinden yok olur.
- **İstisna (Rust):** Bir makro çağrısının veya özniteliğin argümanları (`vec![...]`, `#[derive(...)]`) bir token ağacıdır: tek yapısı ayraçları olan ham token'lar. Ayraçlar orada korunur, böylece `vec![(1, 2)]` ile `vec![[1, 2]]` farklı kalır; yalnızca kapanış ayracından önceki sondaki virgül atılır.
- **Operatörler ve anahtar kelimeler atılmaz** (`+`, `===`, `!`, `?.`, `async`, `static`, `await`...): anlam taşırlar.

**c) `Unwrap` — gereksiz gruplama parantezleri**
- `parenthesized_expression` (ve Go'nun `parenthesized_type`'ı) her zaman tek çocuğuyla değiştirilir. **Öncelik analizi gerekmez**, çünkü ağacın şekli önceliği zaten kodlar: `(a + b) * c` ile `a + b * c` farklı ağaç şekli üretir, `(a * b) + c` ile `a * b + c` aynı şekli üretir.
- **İstisna (TS/JS):** İçteki ifade optional chain (`?.`) içeriyorsa ve parantez bir üye erişimi veya çağrının nesnesiyse parantez korunur. `(a?.b).c` ile `a?.b.c` semantik olarak farklıdır (short-circuit kapsamı).

**d) `Atomic` — literal'ler tek yaprağa indirgenir**

Tree-sitter'da string literal'leri yaprak değildir (`string_fragment`, `escape_sequence`, `string_start`... çocukları vardır). Bu yüzden kanonikleştirme yaprak token'ları üzerinde değil, literal düğümünün tamamı üzerinde yapılır:

| Literal | Kanonik biçim kuralı |
| :--- | :--- |
| TS/JS string (`'..'`, `".."`) | Kaçış dizileri (`\'`, `\"`, `\n`, `\xHH`, `\uHHHH`, `\u{H..}`, satır devamı) çözülür; tek kanonik biçimde yeniden kodlanır. Geçersiz kaçışta ham metin. |
| TS/JS template literal | v1'de normalize edilmez (yapısal kalır). |
| TS/JS sayı | Tüm JS sayıları IEEE-754 `f64` olduğundan: `0x/0o/0b`, `_` ayraçları ve üs gösterimi çözülür, değer `f64`'e çevrilip Rust'ın en kısa geri-dönüşümlü gösterimiyle yazılır (`0xFF`, `255`, `2.55e2` → `255`). Eski stil sekizlik (`017`) ham kalır. BigInt (`10n`) ayrı tutulur: rakamlar normalize edilir, `n` korunur. |
| Python string | Önek ayrıştırılır (büyük/küçük harf duyarsız: `r`, `b`, `u`, `f`, `rb`, `br`...). `u` önemsizdir ve atılır; **`b` korunur** (`b'x'` bytes'tır, `'x'` str'dir). Tek/üçlü tırnak farkı yok sayılır; `r` yoksa kaçışlar çözülür ve etiket çözülmüş değerden üretilir (`r'\n'` = `'\\n'`). İnterpolasyonsuz f-string düz string gibi atomiktir (`f'x'` = `'x'`); interpolasyonlu f-string atomik değildir, yalnızca tırnak token'ları kanonikleştirilir (`f'{a}'` = `f"{a}"`). |
| Python sayı | **Tip korunur:** tamsayılar (`0x`, `0o`, `0b`, `_`, harf büyüklüğü) ondalığa çevrilir ve `int:` önekiyle etiketlenir (taşmada `_`'sız küçük harf ham metin); float'lar `f64` en kısa gösterimiyle `float:` önekiyle; sanal sayılar `complex:` önekiyle. Böylece `1` ≠ `1.0` kalır, `1_000` = `1000` ve `0xFF` = `255` olur. |
| Go string (`".."`, `` `..` ``) | Go string'leri bayt dizisidir: kaçışlar (`\n`, `\"`, `\xHH`, `\ooo`, `\uHHHH`, `\UHHHHHHHH`) baytlara çözülür; böylece `"\xc3\xa9"`, `"\u00e9"` ve `"é"` aynı string'dir. Ham string'lerden satır başı (CR) karakterleri atılır (Go spesifikasyonu); böylece `` `a"b` `` = `"a\"b"`. Baytlar geçerli UTF-8 değilse veya bir kaçış geçersizse ham metin. |
| Go rune (`'a'`) | Kod noktası ve `rune:` önekiyle etiketlenir: `'a'` = `'\x61'` = `'\u0061'`, ama `97` değil (varsayılan tipi farklıdır). |
| Go sayı | Go sabitleri kesindir, bu yüzden float'lar `f64`'e **yuvarlanmaz**: etiket, anlamlı basamaklar ve onun kuvveti olarak kesin ondalık değerdir (`1.5e3` = `1500.0` → `float:15e2`; `0.1` ≠ `0.10000000000000000001`). Tamsayılar `int:` önekiyle ondalığa çevrilir (`0x1F`, `0o37`, `037` → `int:31`: baştaki `0` sekizlik demektir). Sanal sayılar `imag:` öneki alır (`1i` = `1.0i`). Onaltılık float'lar ham kalır. |
| Rust string (`".."`, `r#".."#`, `b".."`, `c".."`) | Kaçışlar (`\n`, `\xHH`, `\u{H..}`, satır devamı) çözülür ve etiket çözülmüş değerdir; böylece ham string kaçışlı yazımına eşittir (`r"a"` = `"a"`). **`b` ve `c` önekleri korunur** (`&[u8]` ve `&CStr` farklı tiplerdir); `br".."` = `b".."`. UTF-8 olmayan bayt string'leri baytlarıyla etiketlenir. |
| Rust karakter ve bayt (`'a'`, `b'a'`) | `char:` veya `byte:` önekiyle kod noktası: `'A'` = `'\x41'` = `'\u{41}'`, ama `b'A'` (bir `u8`) `'A'` değildir. |
| Rust sayı | Go'daki gibi değerler kesindir: tamsayılar ondalığa (`0x1F`, `0o37`, `3_1` → `int:31`), float'lar kesin ondalık değerlerine (`1.5e3` = `1500.0`, `1.` = `1.0`) çevrilir. **Tip son eki korunur** (`1u8` → `int:1:u8`, yani `1` ≠ `1u8`); ondalık bir tamsayıdaki `f32`/`f64` onu float yapar (`2f32` = `2.0_f32`). |
| Rust görünürlüğü (`pub`, `pub(crate)`) | Sıkıştırılmış metniyle etiketlenen tek yaprak (`pub( crate )` = `pub(crate)`); böylece bir görünürlüğün daraltılması tek düğümün güncellenmesidir ve bir dosyadaki çok sayıda `pub` token'ı öğeler arasında eşlenmez. |
| Regex | Ham metin. |

**e) Yapısal eşdeğerlikler (sentetik normalizasyon)**

| Durum | Kural |
| :--- | :--- |
| TS/JS ok fonksiyonu tek parametre: `x => x` vs `(x) => x` | Parantezsiz parametre, gramere uygun sentetik `formal_parameters` sarmalayıcısıyla hash'lenir. |
| TS/JS tırnaklı nesne anahtarı: `{'a': 1}` vs `{a: 1}` | Değeri geçerli bir tanımlayıcı olan string anahtar `property_identifier` olarak etiketlenir. |
| Python `return 1, 2` vs `return (1, 2)` | `expression_list` türü `tuple` takma adıyla hash'lenir (`canonical_kind`). |
| Python `a, b = c` vs `(a, b) = c` | `pattern_list` türü `tuple_pattern` takma adıyla hash'lenir. |
| İsimli import/export listesi sırası: `import { b, a }`, `export { b, a }`, `from m import b, a`, `import os, sys` | Belirtici (specifier) çocukları hash'e göre sıralanır (sırasız küme olarak ele alınır). |
| JSX metni: `<div>\n  hello\n</div>` vs `<div>hello</div>` | React'in JSX boşluk kuralı uygulanır: satırlar satır sonlarında kırpılır, yalnızca boşluktan oluşan satırlar atılır, kalanlar tek boşlukla birleştirilir; satır içi boşluklar korunur. Boş kalan JSX metin düğümü atılır. |
| Satır sonunda korunan JSX boşluğu: `<b>a</b> <i>b</i>` vs `<b>a</b>{" "}` + satır sonu + `<i>b</i>` | Yalnızca bir string literal içeren JSX ifadesi metin sayılır. Yan yana metin çocukları (her biri yukarıdaki kuralla temizlenmiş) birleştirilir ve tek bir `jsx_text` yaprağı olarak hash'lenir. |
| TS/JS `new Foo` vs `new Foo()` | `new`'in boş argüman listesi atılır. |
| TS/JS deyimler arasındaki fazladan `;`: `a();;` vs `a();` | Deyim listesindeki `empty_statement` atılır (`if`, `for`... gövdesi olarak değil). |
| TS baştaki `\|` veya `&`: `type T = \| A \| B` vs `type T = A \| B` | Tek üyeli birleşim (union) veya kesişim (intersection) tipi o üyeyle değiştirilir. |
| Python `class A():` vs `class A:` | Boş üst sınıf listesi atılır. |
| Go `import "a"` vs `import ("a")`; `var x int` vs `var (x int)` | Tek başına bir import veya değişken bildirimi, gruplu biçimdeki gibi sentetik bir `import_spec_list` / `var_spec_list` içinde hash'lenir. (`const` ve `type` gruplarının şekli zaten aynıdır.) |
| Go import sırası: `import ("os"; "fmt")` vs `import ("fmt"; "os")` | Bir import listesinin bildirimleri sırasız kümedir (gofmt zaten sıralar). |
| Go `for ;; {}` vs `for {}`; fazladan `;` | Boş `for_clause` ve `empty_statement` atılır. |
| Go `func f() (int)` vs `func f() int` | Tek bir adsız tip içeren sonuç listesi o tiple değiştirilir (`Unwrap`). Adlı sonuç, `(n int)`, korunur. |
| `gofmt -s`: `[]T{T{1}}` vs `[]T{{1}}`; `[]*T{&T{1}}` vs `[]*T{{1}}`; `map[K]V{K{1}: V{2}}` vs `map[K]V{{1}: {2}}` | `UnwrapField("body")`: bir dizi, dilim veya map literal'inin elemanı, anahtarı veya değeri olarak yazılmış bir bileşik literal, tipi eleman, anahtar veya değer tipiyle aynı yazılmışsa (boşluklar yok sayılır) `{...}` gövdesiyle değiştirilir. Dıştaki literal'in tipi kendi metninden, o da atlanmışsa çevresindeki literal'den okunur. `&T{...}` için beklenen tip `*T` olmalıdır ve `&` de gider (`UnwrapField("operand")`). gofmt gibi kural yalnızca sözdizimine bakar: struct tipli `S{T{}}` ya da `[]any{T{}}` `T`'sini korur. |
| `gofmt -s`: `s[a:len(s)]` vs `s[a:]` | Dilim ifadesinin sonu `len(s)` ise, `s` dilimlenen tanımlayıcının kendisiyse ve kapasite yoksa atılır. `s.f[a:len(s.f)]` korunur, gofmt da korur. |
| `gofmt -s`: `for x, _ = range v` vs `for x = range v`; `for _ = range v` vs `for range v` | `range` ifadesinin boş (`_`) ikinci değişkeni atılır; tamamen boş sol taraf `=` veya `:=` ile birlikte atılır. |
| Rust öznitelikleri: `#[derive(Debug)] struct A;` vs aynısı iki satırda | Gramerde öznitelikler, işaretledikleri öğenin kardeşidir. IR kurucu bir öznitelik dizisini (ve aralarındaki yorumları) ve sonraki öğeyi, Python `decorated_definition`'ı gibi sentetik bir `attributed_item` düğümüne sarar; böylece bir öznitelik değişikliği tanımın değişikliğidir (`LanguageAdapter::is_attribute`). |
| Rust `use a::{c, b}` vs `use a::{b, c}` | Bir `use` listesinin adları sırasız bir kümedir (rustfmt onları sıralar). |
| Bir bloğun sonunda Rust `return x;` vs `return x` (`break`, `continue` da) | rustfmt `;` ekler; ifade her iki durumda da akışı keser, bu yüzden deyim ifadenin kendisiyle değiştirilir. `x;` ile `x` farklı kalır. |
| Rust fazladan `;`: `match x { .. };` | `empty_statement` atılır. Parantezler açılır, ancak çağrılan bir alanın çevresindekiler hariç: `(self.f)()` bir alanı, `self.f()` bir metodu çağırır. |

> **Sınır:** Bu kurallar Prettier, Black ve gofmt'nin (`-s` ile ve `-s` olmadan) yaygın dönüşümlerini kapsar; "her formatlayıcı çıktısında bit-bit aynı hash" garantisi verilmez. Kapsam, gerçek Prettier, Black ve gofmt çıktılarından oluşan bir test korpusu ile ölçülür (§12). rustfmt şimdilik eşdeğerlik testleriyle kapsanır; bir rustfmt korpusu Rust çağrı grafiğiyle birlikte planlanmıştır (Faz 11b).

### 6.3. Merkle Hash

`subtree_hash` yapraklardan köke (bottom-up) `blake3` ile hesaplanır. Belirsizliği önlemek için alanlar **uzunluk önekli** ve düğüm tipi **etiketli** kodlanır:

```text
yaprak:   H = blake3( 0x00 || u32_le(len(kind)) || kind || u32_le(len(label)) || label )
iç düğüm: H = blake3( 0x01 || u32_le(len(kind)) || kind || u32_le(n) || H(child_0) || ... || H(child_{n-1}) )
```

- `kind` olarak `canonical_kind` **metni** kullanılır, sayısal `kind_id` değil: aynı aileden farklı gramerler (TS, TSX, JS) farklı `kind_id`'lere sahiptir ve `.ts` → `.tsx` taşımalarının eşleşebilmesi gerekir.
- `Trivia` ve `Drop` düğümleri hash'e girmez; `Unwrap` düğümünün yerine çocuğu, `UnwrapField` düğümünün yerine o alandaki çocuğu girer; `Atomic` düğüm kanonik etiketli bir yaprak olarak girer.
- Sembol adları (tanımlayıcılar) hash'e dahildir; yeniden adlandırma hash'i değiştirir ve bottom-up eşleme ile yakalanır (§6.4).

**Sonuç:** Bir fonksiyon 200 satır aşağı taşınırsa, tek satırdan beş satıra bölünürse, yorumları değişirse, tırnak stili veya trailing comma'ları değişirse alt ağaç hash'i aynı kalır.

### 6.4. Ağaç Eşleme (4 Faz)

Eşleme, GumTree algoritmasının uyarlanmış halidir. Dosya çiftleri şöyle oluşur: değişen dosya → (base, head); git rename'i → (eski yol, yeni yol) **tek dosya çifti** olarak; eklenen dosya → (boş, head); silinen dosya → (base, boş).

**Faz A — Dosya içi Top-Down (izomorfik alt ağaçlar):**
- Her iki ağacın düğümleri `height`'e göre öncelik kuyruğuna alınır; en yüksekten başlanarak `subtree_hash`'i eşit olan ve `height >= min_height` (varsayılan 2) alt ağaçlar eşlenir; eşlenen alt ağacın tüm torunları da eşlenir.
- Aynı hash birden fazla adayda varsa aday çiftler bekletilir ve sonunda ebeveyn Dice benzerliğine göre, eşitlikte ön-sıra indeks farkının en küçüğüne göre (deterministik) seçilir. Yalnızca B fazının tanım kapsamı kısıtını geçen çiftler tutulur; böylece bir tanımın küçük, tekrarlanan bir alt ağacı (bir Rust `pub(crate)`'i, yaygın bir çağrı) başka bir tanıma eşlenmez.

**Faz B — PR geneli birebir taşıma (`CrossFileMoved`):**
- Faz A'dan sonra eşleşmemiş kalan **maksimal** tanım alt ağaçları (`FunctionDef`, `MethodDef`, `ClassOrStructDef`, `InterfaceOrTraitDef`, `TypeAliasDef`; atası da havuzda olanlar hariç) iki havuzda toplanır: `GlobalDeleted` ve `GlobalInserted`.
- Farklı dosyalardaki `subtree_hash`'i birebir eşit çiftler 1:1 eşlenir. Aynı hash'e birden fazla aday varsa önce aynı ada, sonra (yol, satır) sırasına göre seçilir.
- Bu faz bottom-up'tan **önce** çalışır; böylece başka dosyaya taşınmış bir fonksiyon, eski dosyasında benzer yapıdaki ilgisiz bir fonksiyonla yanlışlıkla eşlenmez.

**Faz C — Dosya içi Bottom-Up + Recovery:**
- Eski ağaç son-sıra (post-order) gezilir. Eşlenmemiş, en az bir torunu eşlenmiş her `u` için aday `v`'ler: yeni ağaçta eşlenmemiş, **aynı `canonical_kind`'a sahip** düğümler. Skor:

$$\text{Dice}(u, v) = \frac{2 \cdot |\{(x, y) \in M : x \in \text{desc}(u),\ y \in \text{desc}(v)\}|}{|\text{desc}(u)| + |\text{desc}(v)|}$$

- `Dice >= 0.5` olan en yüksek skorlu aday eşlenir. **Tanım düğümleri için ek kısıt:** sembol adları farklıysa eşik `0.75`'tir (yeniden adlandırma tespiti; daha düşük benzerlikte iki ayrı fonksiyon sayılır). Kökler her zaman eşlenir.
- **Diğer düğümler için tanım kapsamı kısıtı:** Tanım olmayan bir düğüm, yalnızca en içteki kapsayan tanımı kendi kapsayan tanımının eşi olabilecek bir adayla eşlenir. Kapsayan tanımlardan biri zaten eşlenmişse ikisi birbirinin eşi olmalıdır. İkisi de eşlenmemişse nitelikli adları aynı olmalı ya da iki addan hiçbiri karşı tarafta bulunmamalıdır (yeniden adlandırma). Bu kısıt olmadan, bir fonksiyon silinirken başka bir fonksiyon aynı tipte bir parametre kazandığında silinen fonksiyonun `x: number` parametresi yeni `retries: number` ile eşlenir ve iki değişiklik de "`x` -> `retries`" kanıtını listelerdi.
- **Adıyla tanınan üyeler:** Bir Go struct alanı veya arayüz metodu, hem bu fazda hem recovery'de yalnızca aynı adlı bir üyeyle eşlenir (gömülü alanın adı tipinin adıdır). Bu olmadan `struct { Timeout; Retries; Name; debug }` içinden `Retries` silindiğinde kalan alanlar tek bir silinmiş alan yerine konuma göre eşlenirdi (`Retries` → `Name`, `Name` → `debug`...).
- **Recovery:** Eşlenen her `(u, v)` çifti için eşlenmemiş çocuklar üç geçişte, sırayla, en uzun ortak altdizi (LCS) ile eşlenir: (1) aynı `subtree_hash`, (2) aynı `canonical_kind` + aynı `label`, (3) aynı `canonical_kind`. Bu adım olmadan `>` → `>=` veya `foo` → `bar` gibi yaprak değişiklikleri `Updated` yerine silme+ekleme olarak görünürdü.
  - (3)'teki "aynı tür" kuralı anonim token'lar için genişletilir: aynı alan adındaki (`operator`, `kind`...) iki anonim yaprak uyumlu sayılır. `>` ve `>=` tree-sitter'da farklı türlerdir; bu kural olmadan operatör değişikliği `Updated` olamazdı.
  - (2) ve (3)'te tanım düğümleri yalnızca aynı adlı bir tanımla eşlenir. Yeniden adlandırma tespiti yalnızca Dice eşiğiyle (`0.75`) yapılır; aksi halde birbirinin yerine eklenip silinen iki küçük fonksiyon yanlışlıkla `Renamed` olurdu. Tanım sarmalayıcıları (§6.6) sardıkları tanımların adlarını taşır: `export function slugify` sarmalayıcısı, `export { slugify } from "./strings"` re-export'uyla veya başka bir fonksiyonun `export`'uyla eşlenmez.
  - (2) ve (3) ile eşlenen çiftlere recovery özyinelemeli uygulanır.

**Faz D — PR geneli benzerlik tabanlı taşıma (`CrossFileMovedAndUpdated`):**
- Faz C'den sonra havuzlarda kalan tanımlar için Dice **kullanılamaz**: farklı dosyalardaki iki alt ağacın torunları hiç eşlenmemiştir, skor her zaman 0 olur. Bunun yerine eşleme gerektirmeyen **hash çantası benzerliği** kullanılır:

$$\text{BagSim}(u, v) = \frac{2 \cdot |B(u) \cap B(v)|}{|B(u)| + |B(v)|}$$

  Burada `B(x)`, `x`'in `height >= 2` olan torunlarının `subtree_hash` çoklu kümesidir (multiset kesişimi).
- Aday kabul kuralları (aynı rol ailesi şartıyla): (a) **aynı ad**, bu ad her iki havuzda **tek** ve `BagSim >= 0.3`; veya (b) `BagSim >= 0.75`. `__init__`, `constructor`, `render`, `main` gibi yaygın adların çoklu adaylı olduğu durumlarda kural (a) uygulanmaz.
- Kural (a)'da skor `max(BagSim, ShapeSim)`'dir. `ShapeSim` aynı formüldür ama tanımlayıcı adlarını (`identifier`, kısaltılmış özellik adları) yok sayan bir "şekil hash'i" çantası üzerinde hesaplanır. Böylece yerel değişkenleri yeniden adlandırılarak taşınan bir fonksiyon da eşlenir (§12.2 senaryosu). Kural (b) yalnızca `BagSim` kullanır; farklı adlı iki fonksiyonu şekil benzerliğiyle eşlemek yanlış pozitif üretirdi.
- Havuzlar aynı dosya çiftindeki tanımları da içerir: bottom-up'ın kaçırdığı (ör. gövdesi tamamen yeniden yazılmış) aynı dosyadaki aynı adlı tanım burada eşlenir ve `Updated` olur.
- Çiftler skora göre azalan, eşitlikte (eski yol, eski satır, yeni yol, yeni satır) sırasıyla 1:1 açgözlü (greedy) eşlenir. Kabul edilen her çift için iki alt ağaç arasında Faz A + Faz C çalıştırılarak iç aksiyonlar elde edilir.

### 6.5. Düğüm Aksiyonları

Eşleme `M` üzerinden düğüm seviyesinde aksiyonlar türetilir:

- **Deleted:** Eski ağaçta eşlenmemiş düğüm. **Inserted:** Yeni ağaçta eşlenmemiş düğüm. Yalnızca eşlenmemiş bölgenin **kökü** aksiyon üretir (ebeveyni eşlenmiş, dosya kökü olan veya kendisi bir tanım olan düğüm); bir eklenen ifadenin 10 düğümü 10 ayrı aksiyon değildir.
- **Updated:** Eşlenmiş yaprak/atomik düğüm çiftinin `label`'ı (veya anonim token türü) farklı.
- **Moved:** Eşlenmiş `(u, v)` için `parent(u)` ile `parent(v)` birbirine eşlenmemişse **veya** `v`, eşlenmiş kardeşlerinin en uzun artan altdizisinde (LIS) yer almıyorsa (sıra değişikliği).
  - Tanım düğümlerinde "ebeveyn", sarmalayıcıların (`export_statement`, `lexical_declaration`...) üstündeki ilk düğümdür. Böylece bir fonksiyonun `export`'unun kaldırılması taşıma sayılmaz.
  - `subtree_hash`'leri eşit bir çiftin çocuklarında sıra kontrolü yapılmaz: hash eşitliği sıranın kanonik olarak önemsiz olduğunu gösterir (ör. import belirteçleri).
- **CrossFileMoved:** Faz B/D'de eşlenmiş tanım kökleri.

> **Satır kayması taşıma değildir.** Bir dosyanın üstüne fonksiyon eklenince alttaki tüm fonksiyonların satır numaraları değişir ama kardeşler arasındaki göreli sıraları korunur; LCS kuralı sayesinde bunlar `Moved` raporlanmaz.

### 6.6. Sembol Seviyesine Toplama (Aggregation)

GumTree bir PR için yüzlerce düğüm aksiyonu üretir; rapor sembol bazlıdır. Toplama kuralları:

1. Her düğüm aksiyonu, kendisini içeren **en içteki tanıma** atanır (eşlenmiş çiftlerde eski ve yeni taraf aynı tanım çiftidir). Hiçbir tanımın içinde olmayan aksiyonlar dosyanın `<module>` sözde sembolüne atanır.
2. İç içe tanımlar: bir metodun içindeki aksiyon metoda aittir; sınıfa yalnızca hiçbir metodun içinde olmayan aksiyonlar (alan tanımları, kalıtım listesi, dekoratörler) atanır.
3. Her tanım çifti / tekil tanım için bir `SemanticChange` üretilir:

| Durum | `action` |
| :--- | :--- |
| Yalnızca eskide var | `Deleted` |
| Yalnızca yenide var | `Inserted` |
| Ad farklı | `Renamed` (iç değişiklik de varsa kategori onlara göre yükselir) |
| Farklı dosyaya eşlendi, hash eşit / farklı | `CrossFileMoved` / `CrossFileMovedAndUpdated` |
| Tanım düğümü `Moved`, hash eşit / farklı | `Moved` / `MovedAndUpdated` |
| Hash farklı | `Updated` |
| Hash eşit ama ham metin farklı (yorum, biçim, docstring) | `Updated` (kategori `Cosmetic`) |
| Hash ve ham metin eşit, taşınmamış | Değişiklik üretilmez |

4. Taşınan bir sınıfın değişmemiş metotları ayrıca raporlanmaz. Benzer şekilde bütünüyle eklenen veya silinen bir sınıfın metotları değil, yalnızca en dıştaki tanım raporlanır.
5. **Sarmalayıcılar:** Yalnızca tanımları saran bir düğüm (`export function f`, `const f = () => {}`; tanımlar dışında en fazla 4 düğüm) eklenir veya silinirse kanıt üretmez; tanım kendisi raporlanır. Sarmalayıcı taşınırsa içindeki tanımlar taşınmış sayılır.
6. **"Ham metin farklı" karşılaştırması** iç içe tanımlar (sarmalayıcılarıyla birlikte) çıkarılarak yapılır. `<module>` için kalan parçalar ayrıca kırpılıp boşlukları tekleştirilir; böylece bir fonksiyon eklemek/silmek/taşımak `<module>` için sahte bir kozmetik değişiklik üretmez.
7. Her düğüm aksiyonu bir `Evidence` kaydına dönüşür. Düğümden tanım köküne doğru yürünür ve ilk uyan kural kazanır:

| Öncelik | Durum | Kanıt | Kategori |
| :--- | :--- | :--- | :--- |
| 1 | Bir import bildiriminin içinde | `ImportChanged` | Taşıma: `Cosmetic` (yan etkili import'ta `Structural`); yan etkili import ekleme/silme: `Behavioral`; diğerleri: `Structural` |
| 2 | Bir export bildiriminin listesinde (bildirdiği tanımın içinde değil) | `ExportChanged`; silinen re-export: `ExportRemoved` | `Structural`; silinen re-export: `BreakingApi` |
| 3 | Bir Go package bildiriminin içinde (`package pricing`: import edenlerin pakete eriştiği ad; eklenen veya silinen her dosyada bulunur) | `ExportChanged` | `Structural` |
| 4 | Bir tip annotation'ının içinde | `TypeAnnotationChanged` | `Structural` |
| 5 | Tanımın kendi parametre listesinde, default değer dışında | `SignatureChanged` | `Structural` (uyumsuzluk §6.8 ile ayrıca `BreakingApi` kanıtı ekler) |
| 6 | Güncellenen anonim token | `OperatorChanged` | `Behavioral` |
| 7 | `ControlFlow` düğümünün `condition` alanında | `ConditionChanged` | `Behavioral` |
| 8 | Literal | `LiteralChanged` | `Behavioral` |
| 9 | Eklenen/silinen/taşınan deyim (ebeveyni blok) | `StatementInserted` / `StatementDeleted` / `StatementMoved` | `Behavioral` |
| 10 | Aynı deyim içinde en yakın `return`/`throw` veya çağrı | `ReturnOrThrowChanged` / `CallChanged` | `Behavioral` |
| 11 | Diğer | aksiyona göre `StatementInserted` / `StatementDeleted` / `ExpressionChanged` / `StatementMoved` | `Behavioral` |

   Arayüz/tip tanımlarının içindeki kanıtlar tablodan bağımsız olarak `Structural`'dır (tiplerin çalışma zamanı davranışı yoktur); ancak tanım export ediliyorsa bir üyenin silinmesi veya güncellenmesi kullanıcılarını kıracağı için `BreakingApi` olur. Tanımın kendi adının güncellenmesi kanıt üretmez (`Renamed` aksiyonudur). Eklenen veya silinen bir bölgenin içine/dışına taşınan düğüm kanıt olarak raporlanmaz (bölgenin kanıtı onu kapsar), yalnızca satır atfına katılır. Kanıtlar satır bazında birleştirilir ve değişiklik başına en fazla 20 tanesi tutulur (önce en yüksek kategoriler, sonra satır sırası).
8. **Kararlı kimlik:** `id = hex(blake3(category | action | old_file_path | file_path | old_symbol | symbol | ordinal))[..16]` (alanlar `U+001F` ile ayrılır; `ordinal`, sıralanmış listede aynı alanlara sahip önceki değişikliklerin sayısıdır). Satır numaraları kimliğe dahil edilmez; böylece aynı değişiklik sonraki commit'lerde satırı kaysa bile aynı kimliği korur (SARIF `partialFingerprints` ve annotation tekilleştirme için).

### 6.7. Sınıflandırma Karar Matrisi

Bir değişikliğin kategorisi, kendisine uyan tüm kuralların **maksimumudur**.

| Tespit edilen durum | Kategori | Varsayılan PR görünümü |
| :--- | :--- | :--- |
| Hash eşit, yalnızca ham metin farklı: girinti, satır kırma, yorum, docstring, tırnak, trailing comma, gereksiz parantez, sayı yazımı | `Cosmetic` | Gizli (yalnızca istatistikte) |
| Yalnızca import bildirimlerinin veya isimli import belirteçlerinin sırası değişti | `Cosmetic` | Gizli |
| Yan etkili bir import'un (`import "./polyfill"`) diğer import'lara göre sırası değişti | `Structural` | Detay bölümünde not |
| Tanım dosya içinde taşındı, hash eşit | `Structural` | Tek satır: `Moved: L12 → L98` |
| Tanım başka dosyaya taşındı, hash eşit; export değil **veya** eski yoldan import eden kalmadı **veya** eski dosya yeniden export ediyor | `Structural` | Tek satır: `CrossFileMoved: utils.ts → pricing.ts` |
| Yalnızca yerel yeniden adlandırma (kurallar aşağıda) | `Structural` | Detay bölümünde |
| Export edilmeyen tanımda yalnızca tip annotation'ı değişti | `Structural` | Detay bölümünde |
| Export edilmeyen tanım silindi ve head'de ona referans kalmadı | `Structural` ("ölü kod temizliği") | Detay bölümünde |
| Koşul, operatör, çağrı, literal, `return`/`throw`, default parametre değeri değişti; ifade eklendi/silindi | `Behavioral` | Öncelikli inceleme listesi |
| Yeni tanım eklendi (`Inserted`) | `Behavioral` | Öncelikli inceleme listesi |
| Taşınırken (dosya içi/dışı) gövde değişti | `max(Structural, iç değişikliklerin kategorisi)` | İç değişikliğe göre |
| Python modül seviyesi kodu değişti (import anında çalışır) | `Behavioral` | Öncelikli inceleme listesi |
| Import bildirimi eklendi, silindi veya değişti (yan etkili import eklenmesi/silinmesi hariç: o `Behavioral`) | `Structural` | Detay bölümünde |
| Export edilmeyen tanım silindi ama head'de hâlâ referans var | `Behavioral` + `DanglingReference` kanıtı | Öncelikli liste + annotation |
| Export edilen tanım silindi, yeniden adlandırıldı veya export'u kaldırıldı | `BreakingApi` | Kırmızı uyarı + annotation |
| Export edilen tanımın imzası uyumsuz değişti (§6.8) | `BreakingApi` | Kırmızı uyarı + annotation |
| Export edilen tanım başka dosyaya taşındı, eski yoldan import eden var ve re-export yok | `BreakingApi` | Kırmızı uyarı + sarkan referanslarda annotation |
| Export edilen arayüz/tipten üye silindi, üye tipi değişti veya opsiyonel üye zorunlu oldu | `BreakingApi` | Kırmızı uyarı |
| Go: export edilen bir struct'ın export edilen alanı ya da export edilen bir arayüzün metodu silindi veya değişti | `BreakingApi` | Kırmızı uyarı |
| Go: paket dışındaki kodun uygulayabildiği (export edilmeyen metodu olmayan) export edilen bir arayüze metot eklendi | `BreakingApi` | Kırmızı uyarı |
| Go: bir struct'a alan eklendi; export edilmeyen bir üyede veya export edilmeyen bir tipte herhangi bir değişiklik | `Structural` | Detay bölümü |
| Go: bir struct alan etiketi değişti (`json:"name"`) | `Behavioral` | Öncelikli liste |
| Rust: export edilen bir struct, enum veya union'ın `pub` alanı ya da varyantı silindi veya değişti; başlığı değişti (generic'ler, `where` koşulu); bir `pub` alan daraltıldı (`pub` → `pub(crate)`); açık bir tuple alanı yer değiştirdi | `BreakingApi` | Kırmızı uyarı |
| Rust: crate dışındaki kodun literal ile kurabildiği (tüm alanları `pub`, `#[non_exhaustive]` değil) export edilen bir struct'a alan, ya da `#[non_exhaustive]` olmayan export edilen bir enum'a varyant eklendi (kapsayıcı `match`'ler kırılır) | `BreakingApi` | Kırmızı uyarı |
| Rust: export edilen bir tip türetilmiş bir trait'i kaybetti (`#[derive(Clone)]`) veya `#[non_exhaustive]` oldu | `BreakingApi` | Kırmızı uyarı |
| Rust: export edilen bir trait'e zorunlu bir öğe eklendi (varsayılan gövdesi olmayan bir metot, bir ilişkili tip, varsayılanı olmayan bir sabit, bir üst trait) veya bir metot varsayılan gövdesini kaybetti | `BreakingApi` | Kırmızı uyarı |
| Rust: `pub use` ile yeniden export edilen bir ad artık export edilmiyor (`pub use a::{b, c}` → `pub use a::b`) | `BreakingApi` | Kırmızı uyarı |
| Rust: bir tipin veya üyenin özniteliği değişti (`#[serde(rename = "x")]`), açık bir ayırt edici değer (discriminant) değişti veya varyantların sırası değişti | `Behavioral` | Öncelikli liste |
| Rust: crate dışında literal ile kurulamayan bir struct'a özel bir alan eklendi veya özel alanı değişti; bir alan daha görünür yapıldı; `#[non_exhaustive]` bir enum'a varyant eklendi; export edilmeyen bir tipte herhangi bir değişiklik | `Structural` | Detay bölümü |

**"Export edilen" tanımı:**
- **TS/JS:** `export function/class/const/interface/type`, `export default`, `export { a, b as c }` listeleri (aynı dosyadaki tanımlara çözümlenir), `export * from` / `export { x } from` re-export'ları, CommonJS `module.exports = ...` / `exports.x = ...` (en iyi çaba).
- **Python:** Modülde `__all__` varsa yalnızca onda listelenen adlar; yoksa `_` ile başlamayan modül seviyesi adlar. Export edilen sınıfların `_` ile başlamayan metotları ve dunder metotları (`__init__`, `__call__`...) da dışa açık API'dir.
- **Go:** Büyük harfle başlayan adlar. Bir metot, hem adı hem alıcı (receiver) tipi export edilmişse export edilmiştir (`func (c *Client) Do`, `Client.Do`'dur). Struct alanları ve arayüz metotları aynı kurala üye üye uyar (yukarıdaki tablo). Go struct'ları kendine ait davranışı olmayan tiplerdir; bu yüzden birindeki değişiklik deyim değişikliği olarak değil, bir arayüzdeki gibi üyelerine göre değerlendirilir.
- **Rust:** Kısıtsız `pub` taşıyan ve çevreleyen satır içi modüllerinin tümü `pub` olan öğeler; `pub(crate)`, `pub(super)` ve `pub(in path)` bir öğeyi crate içinde tutar. Doğrudan bir `impl Type` metodu kendi `pub`'ına ve açık bir tipe ihtiyaç duyar; `impl Trait for Type` metodu, tip export edilmişse export edilmiştir; açık bir trait'in öğeleri onunla birlikte export edilir. `macro_rules!`, `#[macro_export]` ile export edilir. `pub use` adları yeniden export eder. Struct, enum ve union'lar Go struct'ları gibi üye üye değerlendirilir (yukarıdaki tablo). Bir dosyanın modülünün crate kökünden erişilebilir olup olmadığı henüz denetlenmez: her dosya açık bir modül sayılır (Faz 11b).

**Paket API'si (çağrı grafiği varken):** Yukarıdaki "export edilmiş" tanımı modül bazındadır. Bir paketin içinde iç modüllerin export'ları API değildir: repo dışından kimse onları import edemez, repo içindeki referanslar da değişikliği sarkan referansa çevirirdi (§7.4). Bu yüzden çağrı grafiği kurulduktan sonra, sarkan referans bırakmayan bir `BreakingApi` değişikliği, sembolü paket API'si değilse `Structural`'a indirilir. Kırıcı kanıtları `Structural` olur ve "(not part of the package API)" notu alır. Bir sembol paket API'sidir; şu durumlar hariç:
- test dosyasındadır (§7.6);
- yolunda `_private` biçiminde bir bileşen olan bir Python modülündedir (`pkg/_utils.py`; `__init__.py` sayılmaz) ve onu hiçbir açık paket yeniden dışa açmaz;
- `package.json` girişi bir kaynak dosyaya çevrilebilen bir TS/JS paketindedir (§7.6) ve giriş ne sembolü, ne sınıfını, ne de (`export *` ile) dosyasını açar;
- `package main` olan bir Go dosyasındadır ya da bir `internal/` dizininin (onu yalnızca kendi modülü import edebilir) veya bir `testdata/` dizininin (go aracı yok sayar) altındadır.

Böyle bir paketin dışındaki TS/JS kodu (bir uygulama veya girişi çevrilemeyen bir paket) modül bazındaki kuralı korur. `blastree diff` ve tarayıcı eklentisinde çağrı grafiği olmadığı için onlar da korur. Kural, regresyon setinden doğdu (§12.6).

**Yerel yeniden adlandırma kuralı:** Bir tanımın içindeki tüm `Updated` aksiyonları tanımlayıcı → tanımlayıcı ise ve: (1) eski → yeni ad eşlemesi tutarlı ve birebir (bijektif) ise, (2) her eski ad tanımın içinde bağlanmışsa (parametre; `let/const/var`; Python atama hedefi, `for` hedefi, `except ... as`, comprehension değişkeni; Go `:=` hedefi (`for k, v := range`, `case v := <-ch` ve `switch t := x.(type)` dahil), `var` veya `const` adı; Rust `let` veya `for` deseni, closure parametresi ya da `match`/`if let` desen bağlaması), (3) yeni ad eski tanımda başka bir bağlama için kullanılmıyorsa → `LocalRename` kanıtıyla `Structural`. **Parametre adı istisnası:** TS/JS, Go ve Rust'ta parametre adları API'nin parçası değildir (Structural); Python'da export edilen bir fonksiyonun konumsal-yalnız (`/` öncesi) olmayan bir parametresinin adı değişirse keyword argüman kullanan çağırıcılar kırılır → `BreakingApi`.

### 6.8. İmza Uyumluluk Kuralları (export edilen fonksiyon ve metotlar)

| Eski → yeni | Sonuç |
| :--- | :--- |
| Herhangi bir konuma **zorunlu** parametre eklendi | Kırar |
| Parametre silindi (yeni imzada onu yutacak `Rest`/`KeywordRest` yoksa) | Kırar |
| Konumsal parametrelerin sırası değişti | Kırar |
| Opsiyonel parametre zorunlu oldu | Kırar |
| TS parametre tipi değişti (varyans analizi yapılmaz; ihtiyatlı; tipler alt ağaç hash'iyle karşılaştırılır, yani `{a: T, b: U}` ile `{ a: T; b: U }` aynı tiptir) | Kırar (kanıtta "uyumluluk analiz edilmedi" notu) |
| TS açık dönüş tipi değişti | Kırar |
| Senkron → `async` veya generator (ya da tersi) | Kırar |
| Python: parametre türü değişti (konumsal → keyword-only vb.) | Kırar |
| Python: konumsal-yalnız olmayan parametrenin adı değişti | Kırar |
| **Sona** opsiyonel/default değerli parametre eklendi | Kırmaz |
| Zorunlu parametre opsiyonel oldu | Kırmaz |
| `Rest` / `KeywordRest` parametresi eklendi | Kırmaz |
| TS parametre adı değişti | Kırmaz |
| Yalnızca gövde değişti | Kırmaz (gövdeye göre `Behavioral` olabilir) |

**Go**'da opsiyonel, varsayılan değerli veya keyword parametre yoktur; argümanlar yalnızca konuma göre bağlanır. Bu yüzden kuralları konumsaldır: herhangi bir konumda parametre eklenmesi, silinmesi veya tipinin değişmesi kırar (Go'da örtük dönüşüm yoktur; tipler alt ağaç hash'iyle karşılaştırılır); parametre adının değişmesi kırmaz. Sona değişken sayıda argüman alan bir parametre (`...T`) eklenebilir, çünkü çağrılar derlenmeye devam eder; ama silinmesi veya tipinin değişmesi kırar. Sonuç tipi, adları olmadan tiplerinin listesi olarak karşılaştırılır (`(n int, err error)` = `(int, error)`, `int` = `(int)`): değişmesi kırar; sonucu olmayan bir fonksiyona sonuç eklenmesi çağrıları kırmaz; bir sonucun silinmesi kırar. Alıcı ve tip parametresi değişiklikleri henüz analiz edilmez.

**Rust** aynı konumsal kuralları kullanır: hiçbir şey opsiyonel değildir ve argümanlar konuma göre bağlanır. Alıcı, nasıl alındığına göre tiplenen `self` adlı bir parametredir (`self`, `&self`, `&mut self`; `mut` yalnızca bağlamayı değiştirilebilir yaptığı için `mut self`, `self`'tir); bu yüzden değişmesi çağırıcıları kırar, silinmesi de (metot ilişkili fonksiyona dönüşür) kırar. Dönüş tipi alt ağaç hash'iyle karşılaştırılır; silinmesi kırar, olmayan yere eklenmesi kırmaz. `async` eklenmesi veya kaldırılması kırar. Generic parametreler, ömürler (lifetime) ve `where` koşulları henüz analiz edilmez.

Export edilen sınıflarda: public metot silinmesi/yeniden adlandırılması ve public metot ile constructor imzalarına yukarıdaki kuralların uygulanması. Private üyeler (`#x`, `private`, Python `_x`) hariçtir.

### 6.9. Satır Atfı ve Gürültü Oranı

PR yorumundaki "480 değişen satırın %79'u kozmetik/taşıma" istatistiği şöyle hesaplanır:

1. AST ile analiz edilen her dosya için base ve head içerikleri arasında satır diff'i alınır (`similar` crate, Myers; deterministik).
2. Her eklenen satır (head satır no) ve silinen satır (base satır no):
   - Kozmetik olmayan bir düğüm aksiyonunun (`Inserted`, `Deleted`, `Updated` ve iç `Behavioral`/`BreakingApi` kanıtları) span'iyle kesişiyorsa → **semantik**;
   - değilse, taşınan veya yeniden adlandırılan bir düğümün span'iyle kesişiyorsa → **yapısal**;
   - değilse → **kozmetik**.
3. `noise_ratio_percent = floor(100 × (kozmetik + yapısal) / toplam)`.

Bu yöntemle, 100 satırı yeniden formatlanmış ama tek koşulu değişmiş bir fonksiyonda yalnızca koşul satırı semantik sayılır.

> **Sınır:** Satır diff'i taşımaları bilmez. Bir metot sınıfın başına taşındığında Myers, taşınanı değil aradaki metotları silip yeniden eklenmiş gösterebilir; bu satırlar hiçbir aksiyonla kesişmediği için kozmetik sayılır. Gürültü oranı (`kozmetik + yapısal`) bundan etkilenmez, yalnızca ikisi arasındaki dağılım değişir.

---

## 7. Çağrı Grafiği ve Etki Alanı (Blast Radius)

### 7.1. İndeksleme

- `blastree-git`, head ağacındaki desteklenen ve hariç tutulmayan tüm dosyaların içeriklerini bellek içi verir (`Vec<(path, contents)>`); `blastree-graph` fs'e dokunmaz. `package.json`, `pnpm-workspace.yaml`, `tsconfig.json`, `jsconfig.json` ve `go.mod` dosyaları da metin olarak `project_files` içinde gelir.
- Dosyalar `blastree-graph`'a parse edilmiş (`ParsedFile`) olarak gelir; değişmemiş dosyalar bir kez parse edilir, değişen dosyalar için diff aşamasında üretilen head ayrıştırması yeniden kullanılır. Referans çözümleme dosya başına `rayon` ile paralel yapılır (`parallel` özelliği); sonuçlar dosya yolu sırasıyla birleştirilir.

**Graf:** Kendi sıkıştırılmış komşuluk listesi (düğüm indeksleri, `BTreeMap` ile tekilleştirilmiş kenarlar, her düğümün çağırıcıları anahtar sırasıyla). `petgraph` gerekmez: graf yalnızca gelen kenarlarda BFS için kullanılır ve deterministik sıra elle korunur. `A → B` kenarı "A, B'ye bağımlıdır (çağırır, örnekler, render eder, kalıtır, değer veya tip olarak kullanır)" demektir.

- Kenarlar yalnızca **kullanım** referanslarından (`Call`, `New`, `JsxElement`, `Decorator`, `ValueRef`, `Extends`, `TypeRef`) çıkar. `Import`/`ReExport` referansları kenar değildir (aksi halde her dosyanın `<module>`'ü içe aktardığı her sembolün çağırıcısı olurdu); yalnızca bağlama (binding) tablosunu, sarkan referans tespitini ve test kapsamını besler.
- Kendine giden kenarlar (özyineleme) eklenmez.

- Düğümler nitelikli adlarla tekilleşir: aynı dosyadaki `A.render` ve `B.render` ayrı düğümlerdir.
- Her dosyanın bir `<module>` düğümü vardır (modül seviyesi çağrılar ve route kayıtları buradan çıkar).
- TS overload imzaları (`function_signature`) tek düğümde birleştirilir; isimsiz `export default` ifadesi `default` adını alır.
- Aynı çift arasındaki birden çok referans tek kenara indirgenir; en yüksek güven tutulur.

### 7.2. Modül Çözümleme

**TypeScript / JavaScript**
1. Göreli belirteçler (`./`, `../`): sırasıyla tam yol; `.ts .tsx .d.ts .js .jsx .mjs .cjs .mts .cts` uzantıları; `/index.(ts|tsx|js|jsx)`. Belirteç `.js/.mjs/.cjs/.jsx` ile bitiyorsa TS karşılığı (`.ts/.mts/.cts/.tsx`) da denenir (ESM TypeScript kalıbı).
2. Göreli olmayan belirteçler: import eden dosyanın üstündeki en yakın `tsconfig.json`/`jsconfig.json` içindeki `compilerOptions.paths`, ardından `baseUrl` (JSONC: yorum ve trailing comma toleranslı; repo içi `extends` zinciri izlenir). Ardından reponun workspace paketleri (monorepo'lar): `@acme/core` ve `@acme/core/money`, `@acme/core` adlı workspace paketinin kaynak dosyalarına çözülür. Bunların hepsi başarısız olursa belirteç harici paket kabul edilir (kenar yok).
3. Barrel re-export'ları (`export * from`, `export { x } from`) en fazla 5 seviye izlenir.
4. CommonJS `require("./x")` en iyi çabayla `Namespace` import olarak ele alınır.

**Python**
1. Kaynak kökleri: `python.source_roots` (varsayılan: repo kökü ve varsa `src/`).
2. `from .mod import x` dosyanın paketine göre; `from pkg.mod import x` → `<kök>/pkg/mod.py` veya `<kök>/pkg/mod/__init__.py`.
3. `from pkg import mod` belirsizdir (`mod` alt modül veya `__init__.py`'deki bir ad olabilir); önce alt modül, sonra ad denenir.
4. `import pkg.mod as m` ardından `m.f()` → nitelikli çağrı olarak çözümlenir.
5. `__init__.py` üzerinden yeniden dışa açılan adlar barrel gibi izlenir.

**Go**
1. Paket bir dizindir. Her `go.mod` bir modül bildirir: `module` yolu `go.mod`'un dizinine eşlenir. Hedefi repo içinde bir dizin olan `replace` yönergeleri (`=> ./tools`) de kendi modül yollarını eşler.
2. Bir import yolu, yolu en uzun eşleşen modül üzerinden (iç içe modüller kazanır) `<modül dizini>/<yolun geri kalanı>`'na çözülür. Yol, test dışı en az bir `.go` dosyası olan bir dizini göstermelidir. Hiçbir modülün içinde olmayan yollar (standart kütüphane, bağımlılıklar) harici pakettir.
3. Niteliksiz adlar önce aynı dosyada, sonra paketin diğer dosyalarında (aynı dizin ve `package` bildirimi; test dosyaları diğer test dosyalarını görür, test dışı dosyalar test dosyalarını görmez), sonra nokta import'larında (`import . "m"`) aranır.
4. `pkg.Ad` ifadesinde `pkg` dosyanın import'larıyla çözülür; yalnızca paketin test dışı dosyalarındaki export edilmiş adlar eşleşir.

**Uygulama ayrıntıları**
- `paths` desenleri en fazla bir `*` içerir; birden çok desen uyarsa tsc gibi en uzun önekli desen kazanır. Hedefler `baseUrl`'e, `baseUrl` yoksa `paths`'i tanımlayan tsconfig'in dizinine göredir. `extends` yalnızca repo içi göreli yollar için izlenir (en fazla 10 seviye; dizi biçiminde son eleman en yakın temeldir); `@tsconfig/node18` gibi paket temelleri yok sayılır. Ayrıştırılamayan bir tsconfig uyarıya dönüşür.
- tsconfig kapsamı: bir tsconfig kendi dizininin altındaki dosyalara uygulanır ve en yakını kazanır; çünkü bir monorepo'nun her paketinin kendi tsconfig'i vardır. İkisinin de bulunduğu bir dizinde `tsconfig.json`, `jsconfig.json`'a üstün gelir. `[typescript] tsconfig` (§9) bunun yerine her dosyaya uygulanan tek bir yapılandırma belirtir.
- Workspace'ler: bir `package.json`'ın `workspaces` alanı (bir dizi veya `packages` dizisi olan bir nesne) ve bir `pnpm-workspace.yaml`'ın `packages` listesi, bildiren dosyaya göreli glob'lar olarak onları tanımlar (`*` `/`'yi geçmez; baştaki `!` hariç tutar). npm ve pnpm'deki gibi bir `p` deseni `p/package.json` olarak eşleştirilir; böylece `!**/test/**` doğrudan bir `test` dizinindeki paketi de hariç tutar. Eşleşen bir dizindeki, bildiren dosya dışındaki, `name` alanı olan her `package.json` bir workspace paketidir; iki paket aynı adı taşırsa ilk yol kazanır ve uyarı verilir.
- Workspace paket dosyaları: bir alt yol (paketin kendisi için `.`, `./money`) `exports` içinde aranır (tam anahtar, yoksa en uzun önekli `*` deseni; koşullar altındaki her hedef string bir adaydır, `null` aday vermez). Eşleşme yoksa ana giriş sırasıyla `source`, `module`, `main`, `types` ve `typings` alanlarını, ardından `src/index` ve `index`'i dener; diğer bir alt yol önce yolun kendisini, sonra `src/` altındaki aynı yolu dener. Derleme dizinindeki bir hedef, paket girişlerinde olduğu gibi (§7.6) kaynağına eşlenir: `./dist/esm/index.js` ve `./dist/types/index.d.ts` → `src/index.ts`.
- Python: `import a.b` yerel olarak `a`'yı bağlar; `a.b.f()` çağrısı `a` paketinden `b` alt modülüne iner. `__init__.py`'si olmayan dizinler isim alanı paketi (namespace package) sayılır. Bir modülde ad aranırken sıra: alt modül, modül seviyesi tanım, o modüldeki import bağlaması (dolaylı adım), `from m import *` modülleri (dolaylı adım).
- Go: takma adı yoksa bir import, yolun son elemanının adını bağlar; ana sürüm elemanı atlanır (`gopkg.in/yaml.v3` → `yaml`, `github.com/a/b/v2` → `b`). `_` import'ları ad bağlamaz. `module` satırı olmayan bir `go.mod` uyarıya dönüşür. Bir `go.mod`'un bildirdiği modül, aynı yolun `replace`'ine üstün gelir.
- Barrel, Python import zinciri ve kalıtım dahil her dolaylı adım en fazla 5 seviye izlenir.
- Hiçbir dosyaya çözülemeyen **göreli** import'lar `unresolved_imports` olarak sayılır; göreli olmayanlar harici paket kabul edilir ve sayılmaz. Go'da repodaki modüllerden birinin içindeki bir import yolu, TS/JS'de ise bir workspace paketinin import'u göreli sayılır.

### 7.3. Kenar Çözümleme ve Güven Seviyeleri

| Referans biçimi | Çözümleme | Güven |
| :--- | :--- | :--- |
| `foo()`, `new Foo()`, `<Foo/>`, `@foo`, değer olarak `foo` — aynı dosyada tek tanım | Aynı dosya | `Exact` |
| Aynı biçimler — `foo` açık bir import ile bağlanmış ve hedef dosyada tanım bulundu | Doğrudan import | `Exact` |
| `ns.foo()` — `ns` namespace/modül import'u | Doğrudan import | `Exact` |
| `this.foo()` / `self.foo()` — çevreleyen sınıfta `foo` var | Aynı dosya | `Exact` |
| Import bir barrel re-export zinciri üzerinden çözüldü | Dolaylı | `SameModule` |
| `this.foo()` / `self.foo()` — `foo` çözümlenmiş bir üst sınıfta | Kalıtım | `SameModule` |
| Import yolu çözülemedi (alias vb.) ama belirtecin işaret ettiği dizinde tek bir `foo` tanımı var | Geri düşüş | `SameModule` |
| `obj.foo()` — `obj`'nin tipi bilinmiyor | Repo genelinde `foo` adlı metotlar | `Heuristic` |
| Niteliksiz `foo()`, yukarıdakilerle çözülemedi, repo genelinde birden çok `foo` | Ad eşleşmesi | `Heuristic` |

**Heuristic patlaması koruması:** Aday sayısı `graph.heuristic_candidate_limit`'i (varsayılan 5) aşan veya ad stoplist'inde olan (`get`, `set`, `map`, `filter`, `push`, `then`, `catch`, `toString`, `append`, `update`, `__init__`... + `graph.stoplist_extra`) dinamik çağrılar için kenar oluşturulmaz; sayıları `stats.unresolved_dynamic_calls`'a eklenir. Repoda hiç adayı olmayan çağrılar (`console.log`, `JSON.parse`, yerleşik `print`) sayılmaz: onlar çözülemeyen değil, repo dışı çağrılardır.

**Nitelikli adların çözümü:** `a.b.c.f()` soldan sağa çözülür. İlk segment: `this`/`self`/`cls` → çevreleyen sınıf; `super` → çevreleyen sınıfın ilk çözülen üst sınıfı (dolaylı); diğerleri → aynı dosyadaki tanım veya import bağlaması. Sonraki her segment bir modülün export'u/alt modülü veya bir sınıfın üyesidir (üst sınıflardan gelen üye dolaylı sayılır). Zincirin herhangi bir yerinde dolaylı adım varsa güven `SameModule`, yoksa `Exact` olur.

**Heuristic'e düşme koşulları:**
- Yalnızca çağrı biçimindeki referanslar (`Call`, `New`, `JsxElement`, `Decorator`) heuristic eşleşmeye girer. `ValueRef`, `Extends` ve `TypeRef` çözülemezse kenar üretmez; aksi halde argüman olarak geçen her yerel değişken aynı adlı fonksiyonlara bağlanırdı.
- Nesnenin tipi bilinmeyen nitelikli çağrılar (`obj.foo()`, `this.repo.save()`, `make().run()`) repo genelinde `foo` adlı **metotlara**; niteliksiz çözülemeyen çağrılar başka dosyalardaki aynı adlı **üst düzey** fonksiyon/sınıflara bağlanır.
- Ad veya niteleyicinin ilk segmenti repo dışı bir modülden import edilmişse (`import axios from "axios"; axios.get()`) heuristic denenmez.
- Repodaki bir modül çözüldüğü halde adı sağlamıyorsa (ve base'de de yoksa) heuristic denenmez.

> TS/JS ve Python'da bir dosyadaki fonksiyon, başka bir dosyadan import edilmeden çağrılamaz. Bu yüzden `SameModule`, taslaktaki "aynı klasörde ad eşleşmesi" anlamında değil, "dolaylı yolla çözümlenmiş" anlamında kullanılır. Go ve Java gibi paket kapsamlı dillerde aynı paketin başka bir dosyasında bulunan ad da `SameModule`'dür; aynı dosyadaki veya açık bir import'un arkasındaki ad (`pricing.Total()`) `Exact`'tir.

**TypeScript tip referansları:**
- Tip konumundaki bir tip adı bir `TypeRef` referansıdır: parametre, dönüş, değişken ve alan açıklamaları, tip argümanları (`Promise<Order>`), birleşim ve demet üyeleri, `as`/`satisfies` hedefleri, arayüz üyeleri ve tip takma adı gövdeleri. `ns.Order` (`nested_type_identifier`) `ns` niteleyicili tek bir referanstır ve `ns.f()` gibi çözülür.
- Referans olmayanlar: tanımlanan ad (`interface Order`, `type Order =`, `class Order`), kapsamdaki bir tip parametresi (çevreleyen fonksiyonun, sınıfın, arayüzün, tip takma adının veya imzanın `<T>`'si), eşlenmiş tipin anahtarı (`[K in keyof T]`) ve çevreleyen koşullu tipte `infer` ile bağlanan ad. `implements` veya arayüz `extends` ifadesinin baş tipi `Extends` referansı olarak kalır; tip argümanları tip referansıdır. `new Map<K, V>()`, `Map`'e bir `New` referansıdır. Yerleşik tipler (`string`, `number`) ad değil anahtar kelimedir.
- Bir `TypeRef` bir `ValueRef` gibi çözülür: aynı dosya, import'lar (`import type` dahil), barrel'lar ve namespace import'ları üzerinden; çözülemezse kenar üretmez (heuristic yok). Çözümleyici tip ve değer ad alanlarını ayırmaz: aynı kapsamda aynı adlı bir tip ve bir değer tek düğümü paylaşır.
- Böylece bir tipin kullanıcıları etki alanına girer: export edilmiş bir arayüz veya tipteki `BreakingApi` kategorili bir değişiklik (silinen veya değişen üye, §6.6) bir tohumdur ve imzası, alanları veya gövdesi tipi anan her sembol etkilenir (1. adım), arkalarında da çağırıcıları. Head'de hâlâ anılırken silinen veya yeniden adlandırılan bir tip, yalnızca import'ta değil her kullanımda sarkan referans verir. `Structural` kalan tip değişiklikleri (eklenen bir üye veya §6.7'deki paket API kuralının düşürdüğü bir `BreakingApi` değişikliği) önceden olduğu gibi tohum değildir.

**Python tip referansları:**
- Bir açıklamadaki (annotation) ad bir `TypeRef` referansıdır: parametre, dönüş ve değişken açıklamaları (sınıf öznitelikleri dahil), bunların alt simgeleri (`list[Order]`, `Optional[Order]`, `Order | None`) ve bir `type Alias = ...` deyiminin sağ tarafı. `models.Order` `models` niteleyicili tek bir referanstır. Düz noktalı bir ad içeren string açıklama (`-> "Order"`, `list["models.Order"]`) ileri referanstır (forward reference) ve aynı şekilde okunur; diğer string'ler ad değildir.
- Referans olmayanlar: açıklama içindeki bir çağrı (`Annotated[int, Field(gt=0)]`: `Field` bir `Call`'dur), taban sınıf (`Extends` referansı), `type Alias = ...` ile tanımlanan ad ve kapsamdaki bir PEP 695 tip parametresi (`def first[T]`, `class Box[T]`, `type Pair[T] = ...`). `type` deyimi bir tanım değildir: referansları çevreleyen kapsama, genellikle `<module>`'e aittir.
- Çözümleme TypeScript'teki gibidir: bir `ValueRef` gibi, heuristic olmadan. `Optional` veya `list` repoda hiçbir şeye çözülmez ve kenar üretmez.

**Go tip referansları:**
- Tip konumundaki bir tip adı bir `TypeRef` referansıdır: alan, parametre, sonuç ve değişken tipleri; map, slice, kanal, işaretçi ve fonksiyon tipleri; tip argümanları, tip doğrulamaları (`v.(Order)`, type assertion), `make([]Order, n)`; arayüz metot imzaları ve bir tip bildirimi veya takma adın sağ tarafı. `models.Order` (`qualified_type`) `models` niteleyicili tek bir referanstır ve `models.F()` gibi çözülür.
- Referans olmayanlar: tanımlanan ad (`type Order struct`), bileşik literal'in tipi (`Order{}` bir `New` referansıdır), gömülü alan veya gömülü arayüz (`Extends` referansı), metodun alıcı tipi (metot zaten ona aittir) ve kapsamdaki bir tip parametresi; jenerik bir alıcının tanımladıkları dahil (`func (l *List[T]) Push(v T)`).

**Go'ya özgü kurallar:**
- **Alıcılar (receiver):** `func (c *Client) Do()` içinde `c.helper()`, paketin herhangi bir dosyasında tanımlanmış olabilen `Client.helper` metoduna çözülür (başka dosyadan ise `SameModule`). Go'da `this` yoktur; alıcı sıradan bir addır, bu yüzden `this`/`self`/`super` özel anlam taşımaz.
- **Gömülü alanlar** (`type Server struct { Handler }`) ve gömülü arayüzler taban sınıf gibi davranır: yükseltilen (promoted) metotları kalıtılmış üyelerdir.
- **Derleme varyantları:** paket aynı adı birden çok dosyada tanımlıyorsa (`open_linux.go`, `open_windows.go`) bir referans her birine kenar alır; derleme kısıtları (build constraints) değerlendirilmez.
- **Niteliksiz heuristic yok:** pakette bulunmayan niteliksiz bir ad ya yerleşik bir addır (`len`, `append`) ya da yerel bir değişkendir; başka bir paketin fonksiyonunu adlandıramaz, bu yüzden hiçbir zaman heuristic kenar almaz. Tipi bilinmeyen değişkenler üzerindeki çağrılar (`e.Total()`) diğer dillerdeki gibi metotlarla eşlenir.
- Yalnızca struct ve arayüzler değil, her adlandırılmış Go tipi metot alabilir (`type Celsius float64`).

### 7.4. Silinen Semboller: Hayalet Düğüm ve Sarkan Referans

Graf head ağacından kurulur; ancak silinen, yeniden adlandırılan veya başka dosyaya taşınan bir sembolün head'de tanımı yoktur. Bu yüzden:

1. Böyle her değişiklik için eski anahtarla `(old_file_path, old_symbol)` bir **hayalet düğüm** eklenir.
2. Head'deki referanslar, head sembol tablosunda çözülemezse base sembol tablosuna karşı da çözülür; hayalet düğüme çözülen her referans bir **sarkan referanstır** ve hayalet düğüme gelen kenar olarak eklenir.
3. Sarkan referanslar, kırılmanın kesin kanıtıdır: ilgili değişikliğe `DanglingReference` kanıtı eklenir ve her referans konumuna `failure` annotation'ı basılır (§10.5).
4. Importları güncellenmiş çağırıcılar ise yeni düğümün (taşınan veya yeniden adlandırılan sembol) normal çağırıcılarıdır.

**Uygulama ayrıntıları**
- Base sembol tablosu, head tablosunun üstüne PR'ın değiştirdiği/sildiği dosyaların base sürümleri bindirilerek kurulur. Bağlamalar (import'lar) head dosyasından, aynı dosyadaki tanımlar dosyanın base sürümünden okunur.
- Base'de çözülen sembol yalnızca **kaldırılmışsa** sarkan referans sayılır: head'de yoksa veya (TS/JS'de) artık export edilmiyorsa. Head'de export edilmiş haliyle duruyorsa çözümleyicinin bir sınırı demektir; sahte kırılma raporlanmaz.
- `import { slugify } from "../utils"` satırının kendisi de sarkan referans konumudur (kenar üretmez); `slugify(...)` çağrısı hem konum hem hayalet düğüme kenardır. Bir barrel'daki eskimiş `export { x } from "./y"` de sarkan referanstır.
- **Kategori yükseltmesi:** Base sembolüne head'den referans kalan her değişiklik, sembol base'de export ediliyorsa en az `BreakingApi`, edilmiyorsa (ör. başka dosyadan import edilen Python `_private` fonksiyonu) en az `Behavioral` olur. Böylece Faz 2'nin geçici olarak `Structural` saydığı export'lu dosyalar arası taşıma, eski yoldan import eden kaldıysa `BreakingApi`'ye çıkar; eski dosya re-export ediyorsa referans barrel üzerinden çözülür ve taşıma `Structural` kalır.
- Değişikliğe tek bir özet `DanglingReference` kanıtı eklenir: "`slugify` is still referenced from src/pages/post.ts:1, src/pages/post.ts:4" (en fazla 5 konum, fazlası "and N more"). Kanıtın satır alanları boştur çünkü konumlar başka dosyalardadır; konumların tamamı `BlastRadius.dangling_references` içindedir. Diff'in aynı dosya için satır kanıtı zaten eklediği durumda (silinen private tanım) yalnızca diğer dosyalardaki konumlar listelenir.

### 7.5. Reverse BFS ve Güven Yayılımı

- **Tohumlar:** Kategorisi `Behavioral` veya `BreakingApi` olan ve bir sembolü olan değişiklikler (silinmiş/taşınmış/yeniden adlandırılmışlar için hayalet düğüm).
- Gelen kenarlar (`Direction::Incoming`) üzerinde katmanlı BFS; maksimum derinlik `graph.max_depth` (varsayılan 5).
- Her düğüm için **ilk ulaşılan katman** (en küçük hop) kaydedilir; aynı katmana birden fazla yoldan ulaşılıyorsa en yüksek zincir güveni, o da eşitse sözlük sırasında en küçük çağrı zinciri seçilir (deterministik).
- Zincir güveni = zincirdeki kenarların `min()`'i.
- Sonuçlar "Kesin etkilenenler" (`Exact`/`SameModule`) ve "Olası etkilenenler" (`Heuristic`) olarak ayrılır; test dosyaları ayrıca "Etkilenen testler" olarak listelenir.
- BFS, değişikliğin head düğümünden ve (farklıysa) base anahtarındaki hayalet düğümden birlikte başlar; böylece yeniden adlandırılan bir sembolün hem güncellenmiş hem de sarkan çağırıcıları tek etki alanında görünür. `changed_symbol` head anahtarıdır, silinen semboller için base anahtarı.
- Çağrı zinciri (`call_chain`) etkilenen sembolden değişen sembole doğru nitelikli adlardır. Eşit güvenli zincirler arasındaki seçim tam anahtarların (dosya yolu + ad) sözlük sırasıyla yapılır.

### 7.6. Giriş Noktaları ve Test Dosyaları

**Test dosyası kalıpları (varsayılan, `tests.patterns` ile değiştirilebilir):** `**/*.test.{ts,tsx,js,jsx,mjs,cjs}`, `**/*.spec.{ts,tsx,js,jsx,mjs,cjs}`, `**/__tests__/**`, `**/test_*.py`, `**/*_test.py`, `**/tests/**`, `**/conftest.py`, `**/*_test.go`.

**Giriş noktası kuralları:**

| Tür | Varsayılan tespit kuralı |
| :--- | :--- |
| `HttpRoute` | Python dekoratörleri: `@<x>.get/post/put/patch/delete/route/api_route` (Flask, FastAPI, blueprint/router). TS/JS: `<app\|router\|server>.<get\|post\|put\|patch\|delete\|all\|use\|route>(yol, handler)` çağrısında değer olarak geçilen handler. Next.js: `app/**/route.(ts\|js)` dosyalarında export edilen `GET/POST/PUT/PATCH/DELETE`; `pages/api/**` default export'u. Go: ilk argümanı string bir yol olan (`"/users"` veya Go 1.22'deki gibi `"GET /users/{id}"`) bir `<x>.<HandleFunc\|Handle\|GET\|Get\|POST\|Post...>(kalıp, ..., handler)` çağrısının son argümanı (bir fonksiyon adı veya literal'i): `net/http`, gorilla/mux, gin, echo, chi, fiber. |
| `Main` | Python: `if __name__ == "__main__":` bloğunu içeren dosyanın `<module>`'ü; `main` adlı modül seviyesi fonksiyon. TS/JS: `package.json` `bin` dosyalarının `<module>`'ü. Go: `package main` içindeki `func main`. |
| `ScheduledJob` | `@<x>.task`, `@shared_task`, `cron.schedule(ifade, handler)`, Go `<x>.AddFunc(spec, handler)` (robfig/cron). |
| `PublicPackageExport` | Paket giriş dosyalarının export'ları: `package.json` `main`/`module`/`exports` (kaynak dosyaya çözümlenmiş), Python üst düzey paketin `__init__.py`'si, Go'da bir `go.mod`'un dizinindeki paket (`package main` değilse). **Her modülün her export'u giriş noktası değildir**; aksi halde kütüphanelerde risk skoru her PR'da 100'e doyardı. |
| `Configured` | `.blastree.toml` → `[entry_points] files / decorators / call_patterns`. |

**Uygulama ayrıntıları**
- `package.json` (kökte veya alt dizinlerde): `bin` dosyalarının `<module>`'ü `Main`; `main`/`module`/`exports` (iç içe koşullu export nesneleri dahil tüm metin değerleri) dosyalarının export'ları `PublicPackageExport`. Derleme çıktısı yolları kaynağa çevrilir: önce yolun kendisi ve uzantısız hali TS sırasıyla denenir, sonra `dist/`, `distribution/`, `lib/`, `build/` veya `out/` öneki (ve hemen ardından gelen bir `esm/`, `cjs/`, `mjs/` ya da `types/` klasörü) `src/` veya `source/` ile değiştirilir (`dist/index.js` → `src/index.ts`, `distribution/index.js` → `source/index.ts`); bir bildirim dosyası uzantısının tamamını kaybeder (`dist/index.d.ts` → `src/index.ts`). Giriş dosyaları, onların `export *` ile ulaştığı dosyalar ve tüm `PublicPackageExport` sembolleri §6.7'deki paket API'sini oluşturur. Giriş dosyasının re-export'ları izlenir: `export * from` ile açılan hedef dosyanın export'ları ve `export { x } from` ile açılan semboller de `PublicPackageExport` olur.
- Go: bir modülün kök dizinindeki test dışı dosyaların export edilmiş üst düzey adları `PublicPackageExport` olur.
- Python üst düzey paketi, bir kaynak kökünün hemen altındaki `__init__.py`'dir. Onun üst düzey export'ları ve `_` ile başlamayan import bağlamalarının çözüldüğü semboller `PublicPackageExport` olur (`from .pricing import total` → `pricing.total`).
- `[entry_points] files` glob'una uyan dosyanın `<module>`'ü ve export'ları; `decorators` (ör. `app.route`) ile süslenen tanım; `call_patterns` (ör. `app.get`) çağrısına son argüman olarak geçen handler (ad ise çözülür, satır içi fonksiyonsa çağrıyı içeren sembol) `Configured` olur.
- Bir düğüm birden çok kurala uyarsa ilk atanan tür kalır (dil ipuçları, yapılandırılmış kurallar, `package.json`, Python paketleri sırasıyla).
- Test kalıpları `/` sınırını aşmayan `*` ile eşleşir (`**` dizinleri aşar); `**/tests/**` kökteki `tests/` dizinini de kapsar.

### 7.7. Deterministik Risk Skoru (0–100)

Tüm hesap **tamsayı aritmetiğiyle** yapılır (platformlar arası kayan nokta farkı olmaz).

1. **Değişiklik puanı:** her `BreakingApi` değişikliği **+25**, her `Behavioral` değişikliği **+8**.
2. **Çağırıcı puanı:** Tüm tohumların etki alanlarındaki etkilenen semboller **global olarak tekilleştirilir** (bir sembol birden çok değişiklikten etkileniyorsa en küçük hop ve en yüksek güvenle **bir kez** sayılır). **Test dosyalarındaki semboller puan almaz.**

   | | `Exact` / `SameModule` | `Heuristic` |
   | :--- | :---: | :---: |
   | hop = 1 | +4 | +2 |
   | hop ≥ 2 | +2 | +1 |

3. **Giriş noktası puanı:** Etkilenen (veya doğrudan değişen) her tekil giriş noktası **+10**.
4. **Test kapsamı çarpanı:** Her tohumun etki alanında en az bir test dosyası varsa (veya PR'da değişen bir test dosyası tohuma doğrudan referans veriyorsa) `skor = floor(ham × 85 / 100)`.
5. `skor = min(100, skor)`.

**Risk bantları:** 0–29 **Düşük**, 30–69 **Orta**, 70–100 **Yüksek**.

**Netleştirmeler:**
- Çağırıcı tekilleştirmesinde en küçük hop ve en yüksek güven birbirinden bağımsız seçilir (bir sembol bir tohumdan hop 2 `Exact`, diğerinden hop 1 `Heuristic` ile etkileniyorsa hop 1 `Exact` sayılır).
- "Doğrudan değişen giriş noktası", tohum düğümünün kendisinin giriş noktası olmasıdır.
- Test kapsamı çarpanı yalnızca **her** tohum kapsandığında uygulanır. Kapsam: tohumun etki alanında (`max_depth` içinde) bir test dosyası sembolü vardır veya PR'da değişen bir test dosyası tohumu doğrudan import eder. Tohum yoksa çarpan uygulanmaz.
- `breakdown` sırası: `breaking_change`, `behavioral_change`, `direct_caller`, `indirect_caller`, `possible_direct_caller`, `possible_indirect_caller`, `entry_point`, `test_coverage`, `cap`; sayısı 0 olan kalemler yazılmaz.

**Örnek:** 1 `BreakingApi` + 2 `Behavioral` → 25 + 16 = 41. Tekil etkilenenler: 3 kesin hop-1 (12), 1 olası hop-1 (2), 4 kesin hop≥2 (8), 1 giriş noktası (10) → ham 73. Tüm tohumlar testle kapsanmış → ⌊73 × 85 / 100⌋ = **62/100 — Orta Risk**. Rapor `breakdown` alanında her kalemi gösterir.

---

## 8. Çoklu Dil Desteği Stratejisi

- **Faz 1 dilleri:** TypeScript/TSX/JavaScript (`tree-sitter-typescript` iki dil + `tree-sitter-javascript`; düğüm türleri büyük ölçüde ortak olduğundan tek adaptör ailesi) ve Python (`tree-sitter-python`).
- **Go** (`tree-sitter-go`, Faz 7): ayrıştırıcı, kanonikleştirme, diff kuralları ve çağrı grafiği (§7.2, §7.3): `go.mod` modül yolları, dizin olarak paket, bir paketin dosyaları arasındaki çağrılar için `SameModule`, import üzerinden `Exact`.
- **Rust** (`tree-sitter-rust`, Faz 11): 11a ayrıştırıcıyı, kanonikleştirmeyi ve diff kurallarını ekler; Rust dosyaları çağrı grafiğine yalnızca aynı dosya kenarlarıyla ve ada göre `Heuristic` kenarlarla girer. 11b modül çözümlemeyi (`mod`, `crate::`, `super::`, Cargo workspace'leri), paket API kuralını, bir rustfmt korpusunu ve regresyon setine Rust PR'larını ekler.
- **Sonraki genişleme dilleri:** Java. Paket kapsamlı dillerde (Go, Java) aynı paket içi çözümleme `SameModule`'dür.
- **Tree-sitter sürüm uyumu:** Gramer crate'leri, çekirdek `tree-sitter` crate'inin desteklediği ABI aralığında olmalıdır; sürümler workspace'te birlikte sabitlenir ve bir smoke test her gramerin yüklendiğini doğrular.
- **AST dışı dosyalar:** Markdown, YAML, JSON ve desteklenmeyen diller sessizce atlanmaz; raporda "AST dışı dosyalar" bölümünde satır istatistikleriyle şeffaf biçimde listelenir.

**TS/JS tanım biçimleri (adaptör tarafından tanınması zorunlu):**
`function_declaration`, `generator_function_declaration`, `class_declaration` + `method_definition`, `abstract_class_declaration`, `interface_declaration`, `type_alias_declaration`, `enum_declaration`, `lexical_declaration`/`variable_declaration` içinde değeri `arrow_function`/`function_expression`/`class` olan `variable_declarator` (ör. `export const Price = () => ...` — React bileşenlerinin büyük kısmı), değeri ok fonksiyonu olan sınıf alanları (`public_field_definition`/`field_definition`), `export_statement` sarmalayıcıları ve `export default`.

**Python tanım biçimleri:** `function_definition`, `class_definition` ve bunları saran `decorated_definition` (dekoratörler tanımın parçasıdır; dekoratör değişikliği tanımın değişikliğidir ve giriş noktası tespitinde kullanılır).

**Go tanım biçimleri:** `function_declaration`; tipin içinde yer almasa da alıcı tipine göre `Alıcı.Metot` olarak adlandırılan `method_declaration` (`(c *Client)`, `(l *List[T])` → `Client`, `List`); bir `type` bildiriminin her `type_spec` ve `type_alias`'ı (struct tipi sınıf, arayüz tipi arayüz, gerisi tip takma adıdır; `type` anahtar kelimesi ve bir grubun parantezleri tanım sarmalayıcısıdır, §6.6). Struct alanları ve arayüz metotları tanım değil üyedir. Paket seviyesindeki `var` ve `const`, Python ve TS/JS'deki gibi modül seviyesi koddur. Doc yorumları sıradan yorumlardır (trivia).

**Rust tanım biçimleri:** `function_item`; `struct_item`, `enum_item` ve `union_item` (sınıflar); varsayılan gövdeli veya gövdesiz metotlarıyla (`Trait.metot`) birlikte `trait_item` (bir arayüz); `type_item` (bir tip takma adı); `macro_definition` (bir fonksiyon); tipin içinde yer almasalar da `Tip.metot` olarak `impl Type` ve `impl Trait for Type` metotları; satır içi `mod ad { .. }` modülleri bir yol öneki verir (`api.handler`). Her tanım öznitelikleriyle birliktedir (§6.2). Alanlar ve varyantlar tanım değil üyedir. `const`, `static` ve `impl` başlıkları modül seviyesi koddur. Doc yorumları sıradan yorumlardır (trivia).

---

## 9. CLI ve Konfigürasyon

### 9.1. Komutlar

```text
blastree analyze [--repo <yol>] [--base <rev>] [--head <rev> | --working-tree]
                 [--format terminal|json|markdown|sarif] [--output <dosya>]
                 [--out-json <dosya>] [--out-markdown <dosya>] [--out-sarif <dosya>]
                 [--config <dosya>] [--fail-on-breaking] [--max-risk-score <0-100>]
                 [--max-blast-depth <n>]

blastree diff <eski-dosya> <yeni-dosya> [--format ...]    # İki dosya; çağrı grafiği yok

blastree github [--event-path <yol>] [--token-env GITHUB_TOKEN] [--no-comment] [--no-annotations]
                [--repo] [--config] [--fail-on-breaking] [--max-risk-score] [--max-blast-depth]
                [--format ...] [--output] [--out-json] [--out-markdown] [--out-sarif]
                                                          # Action modu: yorum + check run + annotation

blastree --version
```

- `--base` varsayılanı: `origin/HEAD`'in işaret ettiği dal; yoksa `main`, o da yoksa `master`. Karşılaştırma her zaman `merge-base(base, head)` ile yapılır.
- `--head` varsayılanı `HEAD`. `--working-tree`: head = çalışma dizininin mevcut hali (commit'lenmemiş ve `.gitignore`'da olmayan izlenmeyen dosyalar dahil).
- `--format` stdout'a yazılan biçimdir (varsayılan `terminal`); `--output` bunu bir dosyaya yönlendirir; `--out-*` bayrakları aynı çalıştırmada ek dosyalar üretir. Terminal biçimi renk içermez (snapshot ve log dostu).
- `--max-blast-depth` en az 1'dir; `--max-risk-score` 0–100 aralığı dışında argüman hatasıdır (çıkış kodu 2).
- Hata mesajları stderr'e `blastree: error: <mesaj>` biçiminde yazılır; tetiklenen kapılar `blastree: gate failed: ...` satırıyla açıklanır.
- `diff`: iki dosya aynı görüntü yoluyla (yeni dosyanın verildiği yol) parse edilir, böylece aynı dosyanın iki sürümü gibi eşlenir. Çağrı grafiği yoktur; risk yalnızca değişiklik sayılarından hesaplanır (`breaking_change`, `behavioral_change`). `.blastree.toml` otomatik aranmaz; yalnızca `--config` verilirse `[analysis]` ve `[report]` uygulanır. Çıkış kodu kapı içermez (0 veya 2).

### 9.2. Çıkış Kodları

| Kod | Anlam |
| :---: | :--- |
| `0` | Analiz başarılı, etkin kapıların hiçbiri tetiklenmedi. |
| `1` | Etkin bir kapı tetiklendi: `fail_on_breaking = true` iken `BreakingApi` bulundu **ve/veya** `max_risk_score` ayarlıyken `risk.score > max_risk_score`. İki kapı birbirinden bağımsızdır; ikisi de varsayılan olarak kapalıdır. |
| `2` | Geçersiz argüman veya konfigürasyon, git okuma hatası ya da çalışma zamanı hatası. (`clap`'in argüman hatası kodu da 2'dir.) |

### 9.3. Konfigürasyon Dosyası (`.blastree.toml`)

Repo kökünde aranır (veya `--config`; verilen dosya yoksa hata). Bilinmeyen anahtarlar ve aralık dışı değerler (`max_risk_score > 100`, `max_depth = 0`) hatadır (çıkış kodu 2). Belirtilmeyen her anahtar yerleşik varsayılanı kullanır. `[gates]` değerleri CLI bayraklarıyla birleşir: `fail_on_breaking` bayrak **veya** dosyada açıksa etkindir; `--max-risk-score` dosyadaki değeri ezer.

```toml
[analysis]
max_file_bytes = 1048576
max_nodes = 50000
exclude = ["**/generated/**"]     # Varsayılan hariç tutmalara eklenir
default_excludes = true           # false: varsayılan listeyi kapat

[graph]
max_depth = 5
heuristic_candidate_limit = 5
stoplist_extra = ["handle"]

[gates]
fail_on_breaking = false
max_risk_score = 85               # Belirtilmezse risk kapısı kapalı

[tests]
patterns = ["**/*.test.ts", "tests/**"]   # Belirtilirse varsayılanların yerine geçer

[entry_points]
files = ["src/server.ts"]
decorators = ["app.route", "router.get"]
call_patterns = ["app.get", "router.post"]

[typescript]
tsconfig = "tsconfig.json"

[python]
source_roots = [".", "src"]

[report]
show_cosmetic = false
max_comment_chars = 60000
```

### 9.4. Öncelik Sırası

CLI bayrağı > Action girdisi > `.blastree.toml` > yerleşik varsayılanlar.

`action.yml` girdileri ortam değişkeni olarak alır (betiğe hiçbir zaman doğrudan yerleştirilmez; kabuk enjeksiyonu olmaz) ve CLI bayraklarına çevirir. Boş bırakılan bir girdi (`max-risk-score: ""`) bayrak üretmez; böylece `.blastree.toml` değeri geçerli kalır. `fail-on-breaking: "false"` dosyadaki `fail_on_breaking = true`'yu kapatmaz (bayrak yalnızca açabilir).

---

## 10. GitHub Entegrasyonu ve Raporlama

### 10.1. Kullanıcı Reposundaki Örnek Workflow

```yaml
name: Blastree
on:
  pull_request:
    types: [opened, synchronize, reopened]

permissions:
  contents: read
  pull-requests: write
  checks: write
  security-events: write   # Yalnızca SARIF yüklenecekse

jobs:
  blastree:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
        with:
          fetch-depth: 0          # merge-base hesabı için tüm geçmiş zorunlu
      - uses: <owner>/blastree@v1
        with:
          github-token: ${{ secrets.GITHUB_TOKEN }}
          fail-on-breaking: "false"
          max-risk-score: "85"
          max-blast-depth: "4"
          enable-annotations: "true"
          sarif-output: "blastree.sarif"
      - uses: github/codeql-action/upload-sarif@v4   # Opsiyonel
        if: always()
        with:
          sarif_file: blastree.sarif
```

- SARIF yükleme ayrı bir adımdır; Blastree yalnızca dosyayı üretir. Private repolarda Code Scanning için GitHub Code Security (GHAS) lisansı gerekir.
- `pull_request_target` **önerilmez**: PR kodunu yüksek yetkili token ile işlemek gereksiz risk doğurur.

### 10.2. `action.yml` (Composite Action)

- Action, **önceden derlenmiş** release binary'sini indiren bir composite action'dır (`action.yml` + `scripts/install.sh`): runner OS/mimarisine uygun arşivi GitHub Releases'ten indirir, SHA-256 doğrular ve `blastree github` çalıştırır.
- Arşiv adları sürüm içermez: `blastree-<target>.tar.gz` ve `blastree-<target>.tar.gz.sha256` (`sha256sum` biçimi); böylece `releases/latest/download/...` da çalışır. Arşivin içinde yalnızca `blastree` (`blastree.exe`) vardır.
- Sürüm seçimi: `version` girdisi; boşsa action `vX.Y.Z` etiketiyle kullanılıyorsa o etiket (`github.action_ref`), aksi halde (`@main`, `@v1`) son release. Arşiv, action'ın geldiği repodan (`github.action_repository`; action `uses: ./` ile kullanıldığında bu boş gelir ve `GITHUB_REPOSITORY` kullanılır) kimlik doğrulamasız indirilir. Bu yüzden indirme yalnızca herkese açık bir action reposunda çalışır; private repolarda `binary` girdisi kullanılmalıdır.
- `binary` girdisi indirmeyi atlar ve verilen binary'yi kullanır (kaynaktan derleme; Blastree'nin kendi PR'larındaki canlı test workflow'u `.github/workflows/blastree.yml` bunu kullanır).
- `tar` göreli yollarla çağrılır: Windows'taki Git Bash `tar`'ı `D:\...` gibi yolları uzak sunucu sanar.
- **Release workflow'u** (`.github/workflows/release.yml`): `v*.*.*` etiketi push'lanınca çalışır; önce etiketin `blastree-cli` sürümüyle eşleştiğini doğrular, beş hedefi derler (musl hedefleri `musl-tools` ile ve `CC_<hedef>=musl-gcc`; `aarch64` Linux, `ubuntu-24.04-arm` runner'ında yerel olarak; iki macOS hedefi `macos-latest` üzerinde) ve `gh release create --verify-tag` ile arşivleri ve checksum'ları yayımlar. Release profili: `lto = "thin"`, `codegen-units = 1`, `strip = true`.
- Dockerfile tabanlı action kullanılmaz: `image: Dockerfile` her çalıştırmada Rust derlemesi (dakikalar) demektir ve yalnızca Linux runner'larda çalışır.
- Release binary'leri: `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-msvc`.
- **Girdiler:** `github-token` (varsayılan `github.token`), `fail-on-breaking`, `max-risk-score`, `max-blast-depth`, `enable-annotations`, `enable-comment`, `sarif-output`, `config`, `version`, `binary`.
- **Çıktılar:** `risk-score`, `risk-band`, `breaking-count`, `report-json`. `blastree github` bunları `$GITHUB_OUTPUT`'a yazar; JSON raporu action tarafından `$RUNNER_TEMP/blastree-report.json`'a yazdırılır.

### 10.3. Revizyonlar

- `actions/checkout`, `pull_request` olayında PR'ın **merge commit'ini** çeker (`GITHUB_SHA` = merge commit). Bu yüzden head SHA olay dosyasından (`pull_request.head.sha`), base SHA `pull_request.base.sha`'dan alınır.
- Analiz `merge-base(base.sha, head.sha)..head.sha` arasında yapılır. Base dalı PR açıldıktan sonra ilerlese bile o değişiklikler PR'da "geri alınmış" gibi görünmez.
- Check run ve annotation'lar **head SHA**'ya bağlanır; satır numaraları head dosyalarına aittir.
- Raporda revizyonlar dal adlarıyla gösterilir (`requested: "main"`, `"feature"`); SHA'lar `sha` alanında kalır. Kaynak bağlantılarının tabanı `$GITHUB_SERVER_URL/{owner}/{repo}/blob/{head_sha}/`'dır (GitHub Enterprise Server için de doğru). API adresi `$GITHUB_API_URL`'den okunur.
- Olayda `pull_request` yoksa (ör. `push`) komut çıkış kodu 2 ile hata verir. Head SHA'sı yerelde yoksa hata mesajı `fetch-depth: 0` ipucu içerir.

### 10.4. İdempotent PR Yorumu

- Yorumun ilk satırı gizli işaretçidir: `<!-- blastree:report -->`.
- PR yorumları sayfalı (`per_page=100`, 100'den az sonuç gelene kadar) listelenir; gövdesi işaretçiyle **başlayan** ve yazarı token kimliği olan ilk yorum `PATCH` ile güncellenir; yoksa `POST` ile oluşturulur. Token kimliği `GET /user` ile alınır; Actions'ın `GITHUB_TOKEN`'ı bir uygulama token'ı olduğundan bu çağrı 401/403 döner ve yazar `github-actions[bot]` kabul edilir. Yazar ve "başlar" kontrolü, işaretçiyi içeren ya da alıntılayan bir kullanıcı yorumunun ezilmesini önler.
- GitHub yorum gövdesi 65.536 karakterle sınırlıdır. Rapor `report.max_comment_chars`'ı aşarsa bölümler öncelik sırasının tersine (kozmetik detaylar → yapısal detaylar → olası etkilenenler) kırpılır ve tam raporun job summary'de olduğu belirtilir.

**Yorum yapısı:**
1. **Üst özet:** Risk skoru ve bandı (`62/100 — Orta Risk`), gürültü oranı (`480 değişen satırın %79'u kozmetik/taşıma`), kategori sayıları.
2. **Öncelikli inceleme listesi:** Yalnızca `BreakingApi` ve `Behavioral` değişiklikler; her biri `https://github.com/{owner}/{repo}/blob/{head_sha}/{yol}#L{a}-L{b}` bağlantısıyla.
3. **Etki alanı tablosu:** Değişen sembol | kesin etkilenenler | olası etkilenenler | giriş noktaları | etkilenen testler | örnek çağrı zinciri.
4. **Sarkan referanslar:** Silinen/taşınan sembolleri hâlâ kullanan konumlar.
5. **Katlanabilir detaylar (`<details>`):** Risk skoru dökümü, taşımalar (`Moved`, `CrossFileMoved`), yapısal değişiklikler, kozmetik özet (`report.show_cosmetic = true` ise tek tek liste), olası etkilenenler, AST dışı dosyalar, uyarılar.

- Öncelikli inceleme listesi önce `BreakingApi`, sonra kesin çağırıcı sayısına göre sıralanır ve en fazla 50 satırdır; kalanlar sayıyla belirtilir.
- Sembol adları ve çağrı zincirleri satır içi kod olarak yazılır (`<module>` gibi adlar HTML sanılmasın diye); tablo hücrelerinde `|` kaçırılır.
- Bağlantılar yalnızca bağlantı tabanı verildiğinde (Faz 5, `github` modu) üretilir; CLI'da konumlar düz metindir. Silinen semboller bağlantısız `(deleted)` olarak gösterilir.
- Kırpma sırası: kozmetik → yapısal (taşımalar dahil) → olası etkilenenler. Hâlâ sınırı aşarsa metin satır sınırında kesilir. Her iki durumda sona kırpma notu eklenir.

### 10.5. Check Run, Annotation ve SARIF Eşleme Tablosu

Taslakta §5.3 ile §7.3 arasında çelişki vardı (biri her `Behavioral`'a annotation diyor, diğeri yalnızca ≥3 çağırıcılılara). Tek ve bağlayıcı tablo:

| Durum | Check annotation | SARIF `level` | SARIF `ruleId` |
| :--- | :--- | :--- | :--- |
| `BreakingApi` | `failure` | `error` | `BLAST001` breaking-api |
| Sarkan referans (head'deki referans konumunda) | `failure` | `error` | `BLAST002` dangling-reference |
| `Behavioral` ve (≥3 kesin çağırıcı **veya** değişen sembol ya da etki alanındaki bir sembol giriş noktası) | `warning` | `warning` | `BLAST003` high-impact-behavior |
| Diğer `Behavioral` (`CrossFileMovedAndUpdated` / `MovedAndUpdated` dahil) | `notice` | `note` | `BLAST004` behavior-change |
| `Structural`, `Cosmetic` | — | — | — |

- **Konum:** Annotation, değişikliğin ilk kanıt satırına (`new_line`), kanıt yoksa `new_span`'a basılır; mesaj, özet ve çağrı zinciri içerir. Head'de karşılığı olmayan değişiklikler (ör. referansı kalmamış bir silme) annotation almaz, yalnızca yorumda görünür.
- **Check run:** Head SHA üzerinde `Blastree` adıyla, `status: completed` olarak oluşturulur. `conclusion`: kapı tetiklendiyse `failure`, `BreakingApi` var ama kapılar kapalıysa `neutral`, aksi halde `success`. `output.title`: `Risk 68/100 (medium): 1 breaking, 2 behavioral`; `output.summary`: Markdown rapor (en fazla 65.535 karakter, §10.4 kırpma kurallarıyla).
- **Annotation alanları:** `path`, `start_line`, `end_line`, `annotation_level`, `title` (`BLAST001 Breaking API change`), `message` (SARIF mesajıyla aynı). Payload'lar `blastree-report` içinde üretilir (`annotations`, `workflow_commands`).
- **Gruplama:** GitHub tek istekte en fazla 50 annotation kabul eder. İlk 50'si oluşturma isteğinde, kalanlar 50'lik `PATCH` istekleriyle (aynı başlık ve özetle) eklenir (annotation'lar birikir). Toplam üst sınır 1000; önem sırasına göre (failure → warning → notice, sonra yol/satır) seçilir.

### 10.6. Fork PR'ları ve Yetkisiz Token

Fork'tan gelen PR'larda `GITHUB_TOKEN` salt okunurdur; yorum ve check run istekleri 403 döner.

- Rapor Markdown'u **her zaman** `$GITHUB_STEP_SUMMARY` dosyasına eklenir (yetki olsun olmasın; job sayfasında tam rapor).
- `head.repo` ≠ `base.repo` (veya head reposu silinmiş) ise API'ye hiç yazılmaz ve bir `::notice` ile açıklanır. Token ortam değişkeni (`--token-env`, varsayılan `GITHUB_TOKEN`) boşsa da aynı yol izlenir (`::warning`).
- Yorum veya check run isteği herhangi bir nedenle başarısız olursa (401/403/404 yetki ipucuyla, diğer hatalar olduğu gibi) bir `::warning` basılır; iş başarısız olmaz. Çıkış kodu yalnızca kapılara göre belirlenir.
- Check run oluşturulamadıysa annotation'lar workflow komutlarıyla basılır: `::error file=<yol>,line=<n>,endLine=<m>,title=<başlık>::<mesaj>` (`warning`, `notice` aynı biçimde). GitHub'ın adım başına sınırları nedeniyle her seviyeden en fazla 10 komut, önem sırasına göre; kalanlar tek bir `::notice` ile sayılır. Değerler GitHub'ın kurallarıyla kaçırılır (`%`, `\r`, `\n`; özelliklerde ayrıca `:` ve `,`).

### 10.7. SARIF 2.1.0

- `version: "2.1.0"`, `$schema: "https://json.schemastore.org/sarif-2.1.0.json"`, `runs[0].tool.driver` içinde `name: "Blastree"`, `version`, `semanticVersion` ve §10.5'teki dört kural (`rules`: `id`, `name`, `shortDescription`, `fullDescription`, `defaultConfiguration.level`). `informationUri`, projenin herkese açık bir adresi olana kadar yazılmaz (alan opsiyoneldir).
- Her sonuç: `ruleId`, `ruleIndex`, `level`, `message.text`, `locations[].physicalLocation` (`artifactLocation.uri` repo köküne göre ve yüzde kodlamalı, `uriBaseId: "%SRCROOT%"`; `region.startLine/endLine`), `partialFingerprints: { "blastree/v1": ... }`, `properties: { category, action, symbol }` (sarkan referanslarda yalnızca `symbol`).
- Parmak izi satır numarası içermez: değişikliklerde `change.id`; sarkan referanslarda `<sahibi olan change.id veya base sembolü>:<yol>:<dosyadaki sıra>`.
- Sonuçlar (önem, yol, satır, kural, parmak izi) sırasıyla yazılır. Mesaj: değişiklik özeti, varsa kırıcı kanıtların ayrıntısı ve etki cümlesi ("Affects 3 definite and 1 possible callers, e.g. a <- b <- c."). Örnek zincir önce route/main/job giriş noktasına ulaşan, sonra herhangi bir giriş noktasına ulaşan, sonra en derin kesin, sonra ilk olası zincirdir.
- Zaman damgası içeren alanlar (`invocations` vb.) yazılmaz (determinizm).
- Testlerde resmi SARIF 2.1.0 JSON şemasına karşı doğrulanır: `tests/fixtures/sarif/sarif-schema-2.1.0.json` (OASIS `sarif-spec` deposu, errata01), `jsonschema` crate'i ile ağ erişimi olmadan.

### 10.8. Tarayıcı Eklentisi ve Kurallara Uyum (Faz 6)

Eklenti **kişisel kullanım** içindir: Chrome Web Store'da yayımlanmaz, `chrome://extensions` → Geliştirici modu → "Paketlenmemiş öğe yükle" ile kurulur. Aşağıdaki kurallar, 4 Aralık 2026'da okunan güncel metinlere dayanır ve zorunludur. Metinler değişebileceği için eklentide bir değişiklik yapılmadan önce yeniden okunur.

**Okunan kaynaklar**

- Google Hizmet Şartları (`policies.google.com/terms`) ve Chrome Ek Şartları (`google.com/chrome/terms`). Paketlenmemiş eklenti kurmayı, geliştirici modunu ya da bir sayfanın görünümünü kişisel olarak değiştirmeyi yasaklayan bir madde yoktur. Yasak olanlar şunlardır: Google'ın kendi yazılımını değiştirmek, koruma önlemlerini aşmak, kötü amaçlı yazılım.
- Chrome eklenti belgeleri: "Load unpacked" eğitimi, uzaktan barındırılan kod (remote-hosted code), `content_security_policy` ve content script sayfaları.
- Chrome Web Store Geliştirici Programı Politikaları. Yayımlamasak da iyi uygulama ölçütü olarak uygulanır: tek amaç, en dar izinler, yalnızca gerekli veri, yanıltıcı davranış yok, okunabilir (gizlenmemiş) kod.
- GitHub Hizmet Şartları. §C, Kabul Edilebilir Kullanım Politikalarına uymayı zorunlu kılar. §G.1, GitHub'ın HTML/CSS/JavaScript'ini ve görsel tasarımını kopyalamayı ya da yeniden kullanmayı yasaklar. §H (API Şartları): aşırı sık istek erişimin askıya alınmasına yol açabilir; token paylaşarak hız sınırı aşılamaz.
- GitHub Kabul Edilebilir Kullanım Politikaları. §4: aşırı otomatik toplu etkinlik ve sunuculara aşırı yük yasaktır. §7: kazıma (scraping) bot veya tarayıcıyla bilgi çıkarmaktır, API ile toplama kazıma sayılmaz. §9: aşırı hizmet kullanımı.
- GitHub REST API belgeleri: hız sınırları, iyi uygulamalar, içerik ve PR dosyaları uç noktaları, kişisel erişim token'ları.

**Mimari kararlar (kurallardan türetilmiştir)**

1. **GitHub sayfası değiştirilmez; Chrome yan paneli (`chrome.sidePanel`) kullanılır.** Şartnamenin ilk hâlindeki "PR sayfasına sekme ekleme" fikrinden vazgeçildi.
   - Content script yoktur, GitHub'ın DOM'una dokunulmaz.
   - GitHub'ın HTML/CSS/JS'i ya da görsel tasarımı kopyalanmaz (§G.1). Panelin stili eklentinin kendi CSS'idir.
   - WASM dosyası `web_accessible_resources` ile github.com'daki betiklere açılmaz.
   - GitHub'ın arayüzü değiştikçe bozulma riski de ortadan kalkar.
2. **Veri yalnızca REST API'den alınır.** github.com HTML'i asla veri için okunmaz (AUP §7, kazıma). Sekmenin adresinden yalnızca `owner/repo/pull/N` ayrıştırılır.
3. **Uzaktan kod yoktur.** Bütün JavaScript ve `.wasm` dosyaları eklenti paketinin içindedir. Çalışma anında hiçbir adresten kod indirilmez ya da çalıştırılmaz. `eval` ve `new Function` kullanılmaz.
4. **CSP:** `extension_pages` için `script-src 'self' 'wasm-unsafe-eval'; object-src 'self';` açıkça yazılır. Bu, Chrome'un izin verdiği en dar politikadır; `unsafe-eval` yoktur. WASM yalnızca yan panel sayfasında çalışır.
5. **İzinler en dardır.**
   - `permissions`: yalnızca `sidePanel` ve `storage`.
   - `host_permissions`: yalnızca `https://github.com/*` (etkin sekmenin adresini okumak için) ve `https://api.github.com/*`.
   - `tabs`, `<all_urls>`, `webRequest`, `scripting`, `cookies` istenmez.
6. **Tek ağ hedefi `api.github.com`'dur.** Analitik, telemetri, hata raporlama ya da başka bir sunucu yoktur. Kaynak kod, analiz sonucu ve token hiçbir yere gönderilmez. Tarayıcının çerezleri kullanılmaz (`credentials: "omit"`).
7. **Analizi kullanıcı başlatır.** Panelde "Analyze" düğmesine basılınca bir kez çalışır.
   - Sayfa açılınca otomatik istek, zamanlayıcı, yoklama (polling) ya da arka plan taraması yoktur (AUP §4, §9).
   - Aynı PR için tekrar basıldığında yalnızca PR'ın kendisi okunur (1 istek). Head SHA değişmediyse dosyalar yeniden çekilmez, önceki rapor gösterilir.
8. **İstekler sıralı ve bütçelidir.**
   - İstekler tek tek atılır, eşzamanlı istek yoktur (GitHub'ın iyi uygulamalar sayfası).
   - Analizden önce `GET /rate_limit` (birincil sınırdan düşmez) ile kalan kota okunur. Gereken istek sayısı ve bir pay kotayı aşıyorsa başlanmaz, kullanıcıya sıfırlanma zamanı gösterilir.
   - İstek sayısı en fazla `2 + ⌈dosya/100⌉ + 2 × (AST dosyası)` olur: PR, merge-base, sayfalı dosya listesi, her dosyanın iki hâli.
   - AST'ye uygun olmayan dosyalar (§6.1 politikası) indirilmez.
   - Analiz edilecek dosya sayısı varsayılan olarak en fazla 50'dir; ayarlarda 200'e kadar artırılabilir. Fazlası rapora "analiz edilmedi" olarak yazılır.
9. **Hız sınırına saygı:**
   - 403/429 yanıtında `x-ratelimit-remaining: 0` ise `x-ratelimit-reset`'e kadar istek atılmaz.
   - `retry-after` varsa o süre beklenir.
   - Otomatik yeniden deneme yapılmaz; analiz durur ve kullanıcıya ne zaman tekrar deneyebileceği gösterilir.
   - 404 yanıtı (özel repo, yetkisiz token) "erişim yok" olarak raporlanır, tekrar denenmez.
10. **Önbellek:** Dosya içerikleri `(owner, repo, sha, yol)` anahtarıyla bellek içinde tutulur. Bir SHA'daki içerik değişmediği için önbellek hiçbir zaman bayatlamaz. Panel kapanınca önbellek silinir.
11. **Token isteğe bağlıdır.**
    - Token olmadan yalnızca herkese açık repolar ve saatte 60 istek kullanılabilir.
    - Özel repolar için kullanıcı kendi **fine-grained**, salt okunur ve süresi dolan token'ını girer: yalnızca seçili repolar, "Contents: Read" ve "Pull requests: Read".
    - Token `chrome.storage.local`'da tutulur (senkronize edilmez) ve yalnızca `api.github.com`'a `Authorization: Bearer` başlığında gönderilir.
    - Token asla loglanmaz ve ekranda gösterilmez.
    - Ayarlar sayfası `chrome.storage.local`'ın şifrelenmediğini açıkça söyler; token silme düğmesi vardır.
    - Token başkasıyla paylaşılmaz (ToS §H).
12. **Güvenli görüntüleme:** API'den ya da analizden gelen hiçbir metin `innerHTML` ile sayfaya basılmaz; yalnızca `textContent` ve DOM API'leri kullanılır.
13. **Okunabilir kod:** Eklentinin JS kodu küçültülmez ve gizlenmez. `wasm-bindgen`'in ürettiği bağlayıcı dosya olduğu gibi pakete girer.
14. **Kapsam:** Etki alanı (blast radius) ve risk skoru eklentide yoktur, çünkü tüm repoyu çekmek gerekirdi ve bu §4 ile §9'daki aşırı kullanım sınırlarına takılır. Eklenti yalnızca semantik diff'i gösterir: kategori, aksiyon, kanıt satırları, taşımalar, gürültü oranı. Etki alanı için Action kullanılır.
15. **Yayımlama:** Eklenti yayımlanırsa veya başkalarına dağıtılırsa bu bölüm yeniden değerlendirilir. Bu durumda gizlilik beyanı gerekir; kişisel token yerine GitHub App/OAuth kullanılması önerilir.

---

## 11. Determinizm, Performans ve Güvenlik

### 11.1. Determinizm Kuralları (zorunlu)

1. Süre tabanlı limit yoktur; yalnızca bayt ve düğüm sayısı limitleri.
2. Çıktıya giden hiçbir şey `HashMap`/`HashSet` iterasyon sırasına bağlı değildir; çıktılar her zaman sıralanır: değişiklikler (yol, satır, nitelikli ad, id); etkilenenler (hop, güven azalan, yol, ad).
3. `rayon` sonuçları sıra koruyan `par_iter().map(..).collect::<Vec<_>>()` ile toplanır; birleştirme adımları sıralı yapılır.
4. Her açgözlü seçimin tanımlı bir eşitlik bozucusu vardır (yol, satır, ön-sıra indeksi).
5. Risk skoru ve yüzdeler tamsayı aritmetiğiyle hesaplanır.
6. Yollar repo köküne göre ve `/` ayraçlıdır (Windows dahil).
7. Çıktılarda zaman damgası, mutlak yol veya makine adı bulunmaz.
8. CI'da aynı fixture'lar Linux ve Windows'ta çalıştırılır; JSON çıktıları bayt-bayt karşılaştırılır.

### 11.2. Performans

- Hedef: 500 dosyalık sentetik repoda parse + diff + çağrı grafiği toplam süresi `ubuntu-latest` (4 vCPU) üzerinde **< 2 saniye**.
- Değişmemiş dosyalar bir kez parse edilir; değişen dosyalar iki kez (base + head).
- Büyük ve üretilmiş dosyalar §6.1'e göre analiz dışıdır (DoS/OOM koruması).

### 11.3. Güvenlik

- **Kod çalıştırılmaz:** Yalnızca parse edilir; analiz edilen repo içindeki hiçbir script, hook veya yapılandırma çalıştırılmaz.
- **Sıfır kod sızdırma:** Tüm analiz kullanıcının runner'ında yerel olarak çalışır; kaynak kod hiçbir üçüncü taraf sunucuya veya LLM API'sine gönderilmez. Tek ağ trafiği `github` modunda GitHub API'sinedir.
- Token asla loglanmaz: yalnızca `Authorization: Bearer` başlığında gönderilir; hata mesajları yöntem, yol, HTTP durumu ve API'nin `message` alanından oluşur (testler token'ın stdout/stderr'de geçmediğini doğrular). `tracing` kullanılmaz.
- git çağrıları sabit, güvenli bayraklarla yapılır (`-c core.quotepath=off`, `-z` NUL ayraçlı çıktı, kullanıcı `diff.external`/`textconv` ayarlarını devre dışı bırakan `--no-ext-diff --no-textconv`).

### 11.4. Kod Kalitesi Kapıları

Repo genelinde zorunlu CI kuralları (Linux + Windows): `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. Opsiyonel: `cargo deny check` (lisans ve güvenlik denetimi).

---

## 12. Test ve Doğrulama Stratejisi

1. **Birim testleri:** Her `LanguageAdapter` için rol sınıflandırma, export tespiti, imza çıkarımı, referans çıkarımı ve kanonikleştirme. Eşdeğerlik testleri **iki yönlüdür**:
   - *Eşit olmalı:* `'a'` = `"a"`, `0xFF` = `255`, `1_000` = `1000`, `x => x` = `(x) => x`, `{'a': 1}` = `{a: 1}`, `(a * b) + c` = `a * b + c`, trailing comma ve yorum farkları.
   - *Farklı olmalı:* Python `1` ≠ `1.0`, `b'x'` ≠ `'x'`, `(a?.b).c` ≠ `a?.b.c`, `(a + b) * c` ≠ `a + b * c`, `"1"` ≠ `1`.
2. **Altın snapshot testleri (`insta`):** Her senaryo `tests/fixtures/` altında base/head dosya çiftleri veya küçük repolar olarak tutulur; JSON, Markdown ve SARIF çıktıları snapshot ile doğrulanır. Zorunlu senaryolar:
   - Dosya içi taşıma → `Moved`; yalnızca satır kayması → değişiklik **yok**
   - Başka dosyaya taşıma → `CrossFileMoved` (`Structural`)
   - Export edilen sembol taşındı, eski importlar kaldı → `BreakingApi` + sarkan referanslar
   - Taşınırken mantık değişimi → `CrossFileMovedAndUpdated` (`Behavioral`)
   - Taşınırken yalnızca yerel rename → `CrossFileMovedAndUpdated` (`Structural`)
   - Sona opsiyonel parametre → kırmaz; zorunlu parametre ekleme → `BreakingApi`
   - Python parametre adı değişimi → `BreakingApi`; TS parametre adı değişimi → `Structural`
   - Koşul tersine çevirme → `Behavioral` + `ConditionChanged` kanıtı
   - Docstring değişimi → `Cosmetic`; import sırası → `Cosmetic`
   - Prettier, Black veya gofmt'den (`gofmt -s` dahil) geçirilmiş dosya → tamamı `Cosmetic`
   - Dinamik çağrı → `Heuristic`; barrel üzerinden import → `SameModule`; JSX kullanımı → kenar
3. **Formatlayıcı korpusu:** Gerçek Prettier, Black ve gofmt çıktıları (çevrimdışı üretilip commit'lenmiş) üzerinde kozmetik tespit oranı ölçülür; hedef %100.
   - `tests/fixtures/formatters/src` dağınık biçimde elle yazılmış on TS, TSX, JS, Python ve Go dosyası içerir. Her biri iki ayar setiyle Prettier'dan, Black'ten veya gofmt'den geçirilir; stil ayarı olmayan gofmt için bunlar düz `gofmt` ve `gofmt -s`'dir (`scripts/format-corpus.mjs`; araç sürümleri ve ayarlar o klasörün README'sinde).
   - `crates/blastree-diff/tests/formatters.rs` her sürüm çiftini karşılaştırır (30 çift): her değişiklik `Cosmetic` olmalı, hiçbir satır semantik sayılmamalıdır.
   - İlk çalıştırma 27 yanlış bulgu buldu. Bunlardan JSX'te `{" "}`, `new Foo`, fazladan `;`, baştaki `|`/`&`, `class A():` kuralları (§6.2e) ve imza tiplerinin hash ile karşılaştırılması (§6.8) doğdu. Oran artık %100.
   - Go dosyalarının ilk çalıştırması 22 yanlış bulgu buldu: düz gofmt tek sonuç tipinin parantezlerini atar (`func f() (int)`), `gofmt -s` ise bileşik literal'leri, `len` ile biten dilimleri ve boş `range` değişkenlerini yeniden yazar. Bundan §6.2e'nin sonundaki Go kuralları ve `UnwrapField` işlemi doğdu. Sayı önekleri, import sırası, noktalı virgüller ve hizalama zaten eşdeğerdi.
4. **Determinizm testi:** Aynı analiz iki kez ve Linux/Windows'ta çalıştırılır; çıktılar bayt-bayt eşit olmalıdır. Uçtan uca testler (`crates/blastree-cli/tests/analyze.rs`) `CARGO_TARGET_TMPDIR` altında gerçek git repoları kurar: base `main`'e, head `feature`'a commit'lenir; yazar, tarih ve git konfigürasyonu sabitlenir (`GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`), böylece commit SHA'ları ve snapshot'lar her makinede aynıdır. Dosyalar `fs::copy` ile değil yeniden yazılarak oluşturulur: Windows'ta kopya kaynak dosyanın değiştirilme zamanını korur ve aynı boyutlu bir değişiklik git index'ine değişmemiş görünür.
5. **Şema doğrulama:** SARIF çıktısı resmi 2.1.0 şemasına, JSON çıktısı `schema_version: 1` sözleşmesine karşı doğrulanır.
6. **Gerçek PR regresyon seti:** Açık kaynak TypeScript ve Python repolarından (Faz 7'den beri Go'dan da) en az 10 gerçek refactor/bugfix PR'ı; yanlış pozitif oranı ölçülür. Hedef: `BreakingApi` yanlış pozitif oranı < %5.
   - `scripts/regression.mjs`, 8 projeden (ky, zustand, commander.js, axios, httpx, requests, click, attrs) 12 sıradan PR ile 4 kasıtlı kırıcı PR'ı çalıştırır. Kararlar [`regression.md`](regression.md)'dedir; betik ağ erişimi gerektirdiği için CI'da çalışmaz.
   - İlk çalıştırma sıradan PR'larda 8 `BreakingApi` bulgusu verdi, hepsi yanlış pozitifti: iç modüllerin export'ları. Bundan paket API'si kuralı doğdu (§6.7).
   - Son çalıştırma: 16 PR'da 5 bulgu, hepsi doğru (%0 yanlış pozitif); kasıtlı kırıcı değişikliklerin hepsi yakalanıyor.
   - Go (Faz 7b): 7 projeden (chi, cobra, gin, zap, echo, testify, logrus) 15 sıradan PR ve 4 kasıtlı kırıcı PR. Sıradan PR'lar hiç `BreakingApi` bulgusu vermez; `internal/` altında silinen export edilmiş bir fonksiyonu paket API kuralı düşürür. 4 kırıcı PR 11 bulgu verir, hepsi doğru. Setin tamamı artık 15 projeden 35 PR'dır ve yanlış pozitif oranı %0'dır.
   - TS tip referansı kenarları (Faz 8): yeniden çalıştırma aynı bulguları verir. Tek bir risk puanı değişir: zustand `943af08` 41'den 49'a çıkar, çünkü `devtools` ve modülü artık değişen `StoreApiWithDevtools` tipini kullanır.
   - Python ve Go tip referansı kenarları (Faz 9): yeniden çalıştırma aynı bulguları verir. Tek bir risk puanı değişir: logrus `897f3dd` 25'ten 21'e iner, çünkü `logrus_test.go` içindeki bir test yeniden adlandırılan `FieldLogger`'ı parametre tipi olarak alır; böylece tohum artık bir testle kapsanır (§7.7).
   - Monorepo denetimi (Faz 10, setin parçası değil): TanStack Query'nin beş commit'i (27 kütüphane paketi ile örnek ve entegrasyonlardan oluşan bir pnpm workspace'i), workspace çözümlemesiyle ve onsuz aynı bulguları verir ve yeni bir çözülemeyen import çıkmaz. Etki alanı artık paketler arasında geçer: `query-core` içindeki `hydrate` değişikliği 3 yerine 296 kesin kullanıcıya, React, Preact, Vue, Solid ve Lit paketlerine ve örneklere ulaşır.
7. **Performans benchmark'ı (`criterion`):** 100 ve 500 dosyalık sentetik repolar; hedef §11.2.
   - `crates/blastree-engine/benches/analyze.rs` (`cargo bench -p blastree-engine`) repoları bellekte üretir: ¾ TypeScript, ¼ Python; her dosya önceki üç modülden import eder, sekiz fonksiyon ve bir sınıf içerir. Dosyaların %5'i değişir (bir operatör ve eklenen bir deyim). git hariç `blastree analyze` akışının tamamı çalışır: değişmeyen dosyaların parse'ı, ardından parse, diff, çağrı grafiği, etki alanı ve risk.
   - İlk ölçüm (Intel i7-11800H, Windows): 500 dosya 16 iş parçacığıyla 130 ms, 4 iş parçacığıyla 0,31 sn (`RAYON_NUM_THREADS=4`, runner'ın 4 vCPU'suna yakın); 100 dosya 31 ms / 56 ms.
   - Karşılaştırma için gerçek PR'lar, git dahil uçtan uca: 0,5–0,7 sn (ky, 97 kaynak dosya; axios, 284; httpx, 60).

---

## 13. Aşamalı Uygulama Planı (Milestone ve Kabul Kriterleri)

Fazlar sırayla uygulanır; her faz kabul kriteri doğrulandıktan ve testler geçtikten sonra commit'lenir.

### Faz 0 — Workspace İskeleti ve Kalite Altyapısı
- **Yapılacaklar:** Cargo workspace (edition 2024, resolver 3), altı crate (`blastree-ast`, `blastree-diff`, `blastree-graph`, `blastree-git`, `blastree-report`, `blastree-cli`), `rust-toolchain.toml`, `rustfmt`/`clippy` ayarları, `.gitattributes`, Linux + Windows CI workflow'u.
- **Kabul kriteri:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` ve `cargo test --workspace` hatasız; `blastree --version` çalışır.

### Faz 1 — `blastree-ast`: IR, Kanonikleştirme ve TS/JS/Python Adaptörleri
- **Yapılacaklar:** §5.1–5.4 tipleri; dosya politikası (§6.1); IR inşası ve `NodeTreatment` kuralları (§6.2); Merkle hash (§6.3); TS/TSX/JS ve Python adaptörleri (tanım, export, imza, referans, docstring çıkarımı).
- **Kabul kriteri:** §12.1'deki eşit/farklı tablolarının tamamı geçer; aynı fonksiyonu farklı girinti, tırnak, trailing comma, yorum ve parantezlerle içeren dosyalar aynı `subtree_hash`'i üretir; referans çıkarımı JSX, `new`, dekoratör, callback ve `extends` biçimlerini yakalar.

### Faz 2 — `blastree-diff`: Eşleme, Aksiyonlar, Toplama, Sınıflandırma
- **Yapılacaklar:** 4 fazlı eşleme (§6.4), düğüm aksiyonları (§6.5), sembol toplama (§6.6), sınıflandırma ve imza uyumluluğu (§6.7–6.8), satır atfı (§6.9).
- **Kabul kriteri:** §12.2'deki diff senaryoları `insta` snapshot testlerinden geçer (sarkan referans gerektirenler hariç; onlar Faz 3'te). Senaryolar `tests/fixtures/diff/<senaryo>/{base,head}/` altında tutulur; dosyalar göreli yola göre eşlenir, testler `crates/blastree-diff/tests/scenarios.rs` içindedir ve her senaryoyu determinizm için iki kez çalıştırır.

### Faz 3 — `blastree-graph`: Çağrı Grafiği, Blast Radius, Risk
- **Yapılacaklar:** Modül çözümleme (§7.2), kenar çözümleme ve güven (§7.3), hayalet düğüm ve sarkan referans (§7.4), reverse BFS (§7.5), giriş noktası/test tespiti (§7.6), risk skoru (§7.7).
- **Kabul kriteri:** Açık import ile bağlı A → B → C zincirinde `Exact`, barrel üzerinden `SameModule`, dinamik çağrıda `Heuristic` güveni doğru yayılır ve iki grup ayrı listelenir; taşınan export'un eski importları sarkan referans olarak bulunur; §7.7'deki örnek birebir 62 puan üretir. Senaryolar `tests/fixtures/graph/<senaryo>/{common,base,head}/` altında tutulur (`common` iki tarafta da vardır; `base`/`head` bir tarafa dosya ekler veya üzerine yazar; kaynak olmayan dosyalar `project_files` olur); testler `crates/blastree-graph/tests/scenarios.rs` içindedir, kenar listesini, giriş noktalarını, yükseltilmiş değişiklikleri, etki alanlarını ve risk dökümünü snapshot'lar. §7.7 örneği `risk_score` birim testidir.

### Faz 4 — `blastree-git`, `blastree-report` ve `blastree-cli` Entegrasyonu
- **Yapılacaklar:** git CLI arka ucu (merge-base, rename tespiti, içerik okuma, çalışma ağacı modu), Terminal/JSON/Markdown/SARIF raporlayıcıları, `.blastree.toml`, `analyze` ve `diff` komutları, çıkış kodları.
- **Kabul kriteri:** `blastree analyze --base main --head HEAD --format sarif` resmi şemaya uygun SARIF 2.1.0 üretir; `--format markdown` gerçek bir Git reposunda okunabilir özet basar; determinizm testi (§12.4) geçer.
- **Notlar:** Orkestrasyon (dosya politikası, paralel parse, diff, graf, istatistik) Faz 6'da `blastree-cli/src/pipeline.rs`'ten `blastree-engine` crate'ine taşındı; CLI yalnızca git anlık görüntüsünü motor girdisine çevirir; `blastree-report` yalnızca model ve saf render içerir. `blastree-git` git'i sabit bayraklarla çağırır (`-c core.quotepath=off -c core.autocrlf=false`, `--no-ext-diff --no-textconv --no-color`, `GIT_TERMINAL_PROMPT=0`, `GIT_OPTIONAL_LOCKS=0`); dosya içeriklerini `cat-file --batch` ile okur, `.gitattributes` için `check-attr --stdin` kullanır, kopya tespitindeki `C` kayıtlarını eklenmiş dosya sayar ve sembolik linkleri atlar. Uçtan uca testler graf senaryolarını (§13 Faz 3) gerçek repolarda çalıştırır ve terminal/JSON/Markdown/SARIF çıktılarını snapshot'lar; kapılar, geçersiz konfigürasyon, `analysis.exclude`, çalışma ağacı modu (izlenmeyen dosyalar dahil) ve `diff` komutu ayrıca test edilir. GitHub bağlantıları (`link_base`) ve annotation payload'ları Faz 5'tedir.

### Faz 5 — GitHub Action, Check Run Annotation'ları ve Canlı Test
- **Yapılacaklar:** `blastree github` modu (idempotent yorum, check run + 50'lik annotation grupları, fork fallback'i), release workflow'u (çok platformlu binary'ler + SHA-256), composite `action.yml`.
- **Kabul kriteri:** Test reposunda açılan bir PR'da Action otomatik tetiklenir; tekrar push'ta yorum güncellenir (yeni yorum açılmaz); `BreakingApi` ve yüksek etkili satırlar *Files Changed* ekranında satır içi annotation olarak görünür; fork PR'ında rapor job summary'ye düşer.
- **Notlar:** GitHub API istemcisi `ureq` ile senkron çalışır (`blastree-cli/src/github/`). Uçtan uca testler (`crates/blastree-cli/tests/github.rs`) gerçek git repolarında `blastree github`'ı localhost'taki sahte bir GitHub API'sine karşı çalıştırır: yorum oluşturma ve kendi yorumunu güncelleme (alıntı ve başka kullanıcının yorumu atlanır), check run gövdesi ve `conclusion`, 60 annotation'ın 50 + 10 olarak bölünmesi, fork ve 403 fallback'leri, token yokken davranış, `$GITHUB_OUTPUT` ve step summary. `scripts/install.sh`, `file://` adresli yerel bir sahte release ile (`BLASTREE_RELEASE_URL`) denenir. Canlı kabul testi, repo GitHub'a push'lanıp bir PR açılınca `.github/workflows/blastree.yml` ile yapılır; release workflow'u ilk `v*` etiketinde doğrulanır.

### Faz 6 (Opsiyonel) — WASM ve Tarayıcı Eklentisi
- **Yapılacaklar:** Önce tree-sitter'ın `wasm32` hedefine derlenmesi için teknik keşif (spike); ardından `blastree-wasm` ve PR'ın semantik diff'ini Chrome yan panelinde gösteren Manifest V3 eklentisi (§10.8).
- **Kabul kriteri:** Eklenti `api.github.com` dışında hiçbir sunucuya istek atmadan, GitHub sayfasını değiştirmeden ve yerel WASM motoruyla PR farklarını sınıflandırıp gösterir; §10.8'deki kurallar (izinler, CSP, sıralı ve bütçeli istekler, hız sınırı davranışı) testlerle veya manifest incelemesiyle doğrulanır.
- **Notlar:**
  - **Derleme:** `node scripts/build-extension.mjs` önce `blastree-wasm`'ı `wasm32-unknown-unknown` için derler, sonra `wasm-bindgen --target web` ile `extension/wasm/` klasörüne yazar. Bu klasör üretilir, commit'lenmez. Gerekenler: clang (Windows'ta LLVM paketi; script onu `C:/Program Files/LLVM/bin` altında bulur) ve `Cargo.lock`'taki sürümle aynı `wasm-bindgen-cli`. `strip = true` wasm-bindgen'in okuduğu `target_features` bölümünü de sileceği için script release profilini `strip = "debuginfo"` ile ezer.
  - **WASM arayüzü:** `analyze(json)` bir `AnalyzeRequest` alır: iki revizyon ve her değişen dosya için yollar, içerikler ya da `omitted: "not_analyzable" | "limit"` ile API'nin satır sayıları. Dönen değer, `blastree analyze --format json` ile aynı şemadaki rapordur; çağrı grafiği olmadığı için `blast_radius` ve `dangling` boştur. Çekilmeyen dosyalar raporda yine listelenir: desteklenmeyenler `unsupported_language`, sınırı aşanlar `excluded` olarak.
  - **Eklenti dosyaları:** `github.js` API istemcisidir: sıralı istek kuyruğu, `credentials: "omit"`, hız sınırı hataları. `pull.js` PR'ı, merge-base'i (`compare` uç noktası), sayfalı dosya listesini ve içerikleri yükler; bütçeyi denetler ve SHA ile önbellekler. `render.js` raporu yalnızca DOM API'leri ve `textContent` ile çizer. Diğerleri: `sidepanel.*`, `options.*`, `background.js` (yalnızca `setPanelBehavior`).
  - **Testler:** `extension/test/`, bağımlılık olmadan `node --test` ile çalışır.
    - API istemcisi: sıralılık, çerezsiz istek, token başlığı, hız sınırında yeniden denememe, 404.
    - Yükleyici: merge-base ve head içerikleri, dosya sınırı, bütçe reddi, önbellek.
    - Çizim yardımcıları.
    - Uyumluluk: manifest izinleri ve CSP; `innerHTML`, `eval`, dinamik `import`, zamanlayıcı yasağı; yalnızca `github.com` ve `api.github.com` adresleri; `fetch` yalnızca `github.js`'te.
    - Uçtan uca: sahte API'den yüklenen PR, gerçek WASM modülüyle analiz edilir.
    - `test/panel-harness.html`, yan paneli sahte API ve sahte `chrome` nesnesiyle sıradan bir sayfada çalıştıran bir geliştirme aracıdır.
  - **CI:** CI'daki `extension` işi WASM'ı Ubuntu'da derler ve testleri çalıştırır.

### Faz 7 — Go
- **Yapılacaklar:** Dördüncü dil olarak Go, iki adımda. 7a: gramer, adaptör (kanonikleştirme, tanımlar, referanslar, imzalar, giriş noktası ipuçları), dosya politikası ve diff kuralları (§6.1, §6.2, §6.4, §6.7, §6.8, §8). 7b: çağrı grafiği (`go.mod` ile modül çözümleme, dizin olarak paket, `SameModule` kenarları, `internal/` dizinleri için paket API kuralı), ardından bir gofmt korpusu ve regresyon setine Go PR'ları.
- **Kabul kriteri:** Yalnızca gofmt değişiklikleri `Cosmetic`'tir; §6.7 ve §6.8'deki Go API kuralları testlerle kapsanır; tarayıcı eklentisinin WASM'ı derlenmeye devam eder; 7b'de başka paketlerdeki çağırıcılar import'lar üzerinden bulunur.
- **Durum:** 7a tamam. `tree-sitter-go` harici tarayıcısı (scanner) olmayan saf C'dir ve WASM modülü onunla derlenir. Testler: `blastree-ast/tests/equivalence.rs` ve `extraction.rs` içindeki Go durumları, `go_api` diff senaryosu ve `signature.rs` içindeki Go imza kuralları. 7b'nin çağrı grafiği tamam: `go_module` graph senaryosu paketler arası import'ları, bir paketin dosyaları arasındaki çağrıları, alıcıları, harici bir test paketini, derleme varyantlarını, bir nokta import'unu, başka bir paketten hâlâ çağrılan silinmiş bir export edilmiş fonksiyonu, `internal/` kuralını ve modül kökünün açık API'sini kapsar; `go.mod` ayrıştırıcısı `resolve.rs` içinde bir birim testidir. gofmt korpusu (§12.3) ve regresyon setinin Go PR'ları (§12.6) da tamam; böylece Faz 7 bitti.

### Faz 8 — TypeScript Tip Referansı Kenarları
- **Yapılacaklar:** TS tip konumlarındaki tip adları `TypeRef` referansları (§5.2) ve graf kenarları (§7.1, §7.3) olur; böylece değişen export edilmiş bir arayüz veya tipin kullanıcıları etki alanına girer.
- **Kabul kriteri:** Doğrudan, nitelikli (`ns.Order`) ve jenerik argüman kullanımları `Exact` kenar üretir; gerçek bir tipi gölgeleyen tip parametreleri, eşlenmiş ve çıkarılan adlar kenar üretmez; head'de hâlâ kullanılan silinmiş bir tip her kullanımda sarkan referans verir; regresyon seti %0 yanlış pozitifi korur.
- **Durum:** Tamam. Testler: `extraction.rs` içindeki `typescript_type_references` ve `ts_type_refs` graph senaryosu (üye kaybeden bir arayüz, 1. ve 2. adımda kullanıcılar, bir test dosyası, `implements Repo<Order>`, namespace ile nitelikli bir kullanım, hâlâ kullanılan silinmiş bir tip takma adı ve gölgeleyen tip parametreleri). Regresyon seti aynı bulguları verir; yalnızca bir risk puanı değişir (§12.6).

### Faz 9 — Python ve Go Tip Referansı Kenarları
- **Yapılacaklar:** Python açıklamalarındaki ve Go tip konumlarındaki adlar, Faz 8'deki TypeScript tipleri gibi `TypeRef` referansları (§5.2, §7.3) olur.
- **Kabul kriteri:** Doğrudan, nitelikli (`models.Order`) ve iç içe kullanımlar (`list[Order]`, `map[string]Order`) kenar üretir, Python ileri referansları da öyle; gerçek bir tipi gölgeleyen PEP 695 ve Go tip parametreleri, Go jenerik alıcıları dahil, kenar üretmez; head'de hâlâ kullanılan silinmiş bir tip her kullanımda sarkan referans verir; regresyon seti %0 yanlış pozitifi korur.
- **Durum:** Tamam. Testler: `extraction.rs` içindeki `python_type_references` ve `go_type_references`, ve `py_type_refs` ile `go_type_refs` graph senaryoları (alan kaybeden bir sınıf veya struct, 1. ve 2. adımda kullanıcılar, bir test dosyası, nitelikli bir kullanım, bir ileri referans veya aynı paketteki bir metot, hâlâ kullanılan silinmiş bir tip ve gölgeleyen tip parametreleri). Regresyon seti aynı bulguları verir; yalnızca bir risk puanı değişir (§12.6).

### Faz 10 — Monorepo Workspace'leri
- **Yapılacaklar:** TS/JS'de workspace paketlerinin (`package.json` `workspaces`, `pnpm-workspace.yaml`) import'ları paketlerin kaynak dosyalarına çözülür ve her dosya en yakın tsconfig'i kullanır (§7.2); böylece bir paketteki değişiklik diğer paketlerdeki kullanıcılarına ulaşır.
- **Kabul kriteri:** Bir paket adı ve alt yolları `exports` (tam anahtarlar, `*` desenleri, koşullar), giriş alanları veya kaynak düzeni üzerinden çözülür; derleme çıktıları ve bildirim dosyaları kaynaklarına eşlenir; `!` hariç tutmalı workspace glob'larına uyulur; iç içe bir tsconfig'in `paths`'i kökünkine üstün gelir; bir paketle yalnızca öneki paylaşan bir ad (`@acme/core-extra`) harici kalır; regresyon seti aynı bulguları korur.
- **Durum:** Tamam. Testler: çözümleyici birim testleri `npm_workspaces`, `pnpm_workspace_lists`, `workspace_package_entries`, `nearest_tsconfig_wins` ve `package_file_maps_declarations_to_sources`, ve `ts_workspaces` graph senaryosu (paylaşılan paketi bir imzayı değiştiren ve bir export'u silen bir pnpm workspace'i; bir UI paketinden ve kendi tsconfig `paths`'i olan bir uygulamadan kullanılır; ayrıca `!` deseniyle hariç tutulan bir fixture paketi). Regresyon seti aynı bulguları verir; TanStack Query'de etki alanı paketler arasında geçer (§12.6).

### Faz 11 — Rust
- **Yapılacaklar:** İki adımda beşinci dil olarak Rust. 11a: gramer, adaptör (kanonikleştirme, öznitelikler, tanımlar, referanslar, imzalar, giriş noktası ipuçları), dosya politikası ve diff kuralları (§6.1, §6.2, §6.4, §6.7, §6.8, §8). 11b: çağrı grafiği (`mod`, `crate::`, `super::` ve Cargo workspace'leriyle modül çözümleme, paket API kuralı), ardından bir rustfmt korpusu ve regresyon setinde Rust PR'ları.
- **Kabul kriteri:** Yalnızca rustfmt kaynaklı değişiklikler `Cosmetic` olur; §6.7 ve §6.8'in Rust API kuralları testlerle kapsanır; bir öğeye ilk özniteliğin eklenmesi veya kaldırılması onu tek tanım olarak tutar; tarayıcı eklentisinin WASM'ı hâlâ derlenir; 11b'de diğer modül ve crate'lerdeki çağırıcılar `use` yollarıyla bulunur.
- **Durum:** 11a tamam. `tree-sitter-rust`'ın C ile yazılmış bir harici tarayıcısı (external scanner) vardır ve WASM modülü çözülmemiş C sembolü olmadan hâlâ derlenir. Testler: `blastree-ast/tests/equivalence.rs` (yazımlar, rustfmt tarzı biçimlendirme, farklı anlamlar) ve `extraction.rs` (tanımlar ve export'lar, imzalar, referanslar, giriş noktaları) içindeki Rust durumları, `canon.rs` içindeki literal birim testi ve `rust_api` diff senaryosu (struct alanları ve görünürlük, `#[non_exhaustive]` olan ve olmayan enum varyantları, kaldırılan bir derive, trait öğeleri, alıcılar, `async`, kaldırılan bir yeniden export, bir öğeye eklenen öznitelik, bir closure içindeki yerel yeniden adlandırma ve yalnızca rustfmt kaynaklı bir değişiklik).

### Son Adım — İngilizce'ye Geçiş
- Bu doküman İngilizce `docs/SPEC.md` olarak çevrildi (`SPEC.tr.md` Türkçe kopya olarak kalır); README de çevrildi.

---

## Ek A: Taslak Şartnameden Farklar

**Düzeltilen hatalar**

1. Karşılaştırma `base..head` yerine `merge-base(base, head)..head` (§2, §10.3); Action'da head SHA olay dosyasından alınır.
2. Dosyalar arası benzerlikte Dice yerine hash çantası benzerliği; taslaktaki tanımla skor her zaman 0'dı (§6.4 Faz D).
3. Export edilen sembolün başka dosyaya taşınması, eski importlar kaldıysa `BreakingApi` (§6.7).
4. Python için export tanımı ve parametre adının API olduğu kuralı (§6.7).
5. "Parametre sayısı değişti = BreakingApi" yerine imza uyumluluk tablosu (§6.8).
6. String/sayı literal'leri tree-sitter'da yaprak olmadığı için "atomic" düğüm kavramı (§6.2).
7. Sayı normalizasyonunda tip koruma (Python int/float, JS BigInt) (§6.2).
8. Parantez soymada öncelik analizine gerek olmadığı; optional chaining istisnası (§6.2).
9. Python string önekleri (`b`, `r`, `f`) korunur (§6.2).
10. `.tsx` için ayrı gramer, JS için `tree-sitter-javascript` (§6.1).
11. Annotation kurallarındaki çelişki tek tabloda giderildi (§10.5).
12. Taşınırken değişen fonksiyonun kategorisi `max(Structural, iç kategori)` (§6.7).
13. Risk skorunda global tekilleştirme, test dosyalarının puan dışı tutulması, giriş noktası tanımının daraltılması, tamsayı aritmetiği ve risk bantları (§7.6, §7.7).
14. Süre tabanlı limit kaldırıldı (determinizm) (§6.1, §11.1).
15. Dosya taraması `call-graph`'tan `blastree-git`'e taşındı (mimari kural) (§4.3, §7.1).
16. Entegrasyon testleri crate `tests/` klasörlerine taşındı; kök `tests/` derlenmiyordu (§4.1).
17. Dockerfile tabanlı action yerine önceden derlenmiş binary indiren composite action (§10.2).
18. Fork PR'ları için step summary + workflow komutu fallback'i (§10.6).
19. `SameModule`'ün TS/Python için anlamlı yeniden tanımı (§7.3).

**Tamamlanan eksikler**

20. Düğüm aksiyonlarından sembol seviyesine toplama (§6.6).
21. GumTree recovery fazı ve aynı-tür kısıtı (§6.4 Faz C).
22. LCS tabanlı taşıma tespiti; satır kaymasının taşıma sayılmaması (§6.5).
23. `Renamed` aksiyonu ve yerel rename kuralları (§5.5, §6.7).
24. Faz sırası: PR geneli birebir eşleme bottom-up'tan önce (§6.4 Faz B).
25. Modül çözümleme (TS/JS ve Python) (§7.2).
26. JSX, `new`, dekoratör, callback (değer referansı), kalıtım referansları (§5.2).
27. Nitelikli düğüm kimliği ve `<module>` sözde düğümü (§7.1).
28. Hayalet düğüm ve sarkan referans (§7.4).
29. Heuristic kenar patlaması koruması (§7.3).
30. Somut giriş noktası ve test dosyası kuralları (§7.6).
31. Yaygın TS tanım biçimleri ve Python `decorated_definition` (§8).
32. Docstring'lerin kozmetik kanala alınması (§6.2).
33. Tree-sitter parse hataları, BOM, UTF-8 dışı dosyalar (§6.1).
34. Ek Prettier/Black eşdeğerlikleri ve yan etkili import istisnası (§6.2, §6.7).
35. IR veri modeli düzeltmeleri (yaprak `label`, `field`, `size`, `Span`; `Whitespace` rolü kaldırıldı) (§5.1).
36. Belirsizliksiz hash kodlaması (uzunluk öneki + tip etiketi) (§6.3).
37. `LanguageAdapter`'a `treatment`, `canonical_kind`, `extract_definitions` ve giriş noktası metotları (§5.4).
38. Üst düzey `AnalysisReport`, `schema_version`, kararlı değişiklik kimliği ve kanıt satırları (§5.5, §5.7, §6.6).
39. `.blastree.toml` konfigürasyonu ve öncelik sırası (§9.3, §9.4).
40. CLI komut yüzeyi (§9.1); bağımsız kapılar (§9.2).
41. Satır atfı ve gürültü oranı algoritması (§6.9).
42. Determinizm kuralları (§11.1).
43. PR yorumu boyut sınırı, yazar kontrolü, annotation konumu, SARIF yükleme adımı (§10.4–10.7).
44. Ek hariç tutma kuralları (`linguist-generated`, `@generated`, ek kilit dosyaları) (§6.1).
45. WASM derleme riski ve spike şartı (§4.2, Faz 6).
46. Adlandırma: `semantic-diff` → `blastree` (binary, crate'ler, işaretçi, action).

**Teknoloji değişiklikleri**

47. `git2` → git CLI (`GitBackend` trait'i arkasında); `octocrab + tokio` → `ureq`; `handlebars` → `std::fmt`; eklenenler: `tree-sitter-javascript`, `similar`, `globset`, `toml`, `insta`, `criterion` (§4.2).

## Ek B: Sonraki Sürümlere Bırakılan Konular

- Yerine koyma içermeyen template literal'lerin string ile eşdeğer sayılması.
- Python örtük string birleştirmesi (`"a" "b"` = `"ab"`).
- Fonksiyon ↔ metot dönüşümlerinin (sınıfa taşıma) taşıma olarak tanınması.
- Artımlı (incremental) parse önbelleği.
- Diğer diller: Java.
- Go: imzalarda alıcı (`T` ↔ `*T`) ve tip parametresi değişiklikleri; export edilen paket seviyesi `var`/`const`'ların API sayılması; değişkenler üzerindeki metot çağrıları için tip çıkarımı (`e := &Engine{}; e.Total()` `Heuristic`'tir); derleme kısıtlarının değerlendirilmesi; `go.work` ve `vendor/` dizinleri.

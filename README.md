# Blastree

AST tabanlı semantik diff ve etki alanı (blast radius) motoru. Pull request'leri satır satır değil, derleyicinin gördüğü sözdizimi ağacı üzerinden karşılaştırır; biçim ve taşıma gürültüsünü ayıklar, gerçek mantık değişikliklerini sınıflandırır ve her değişikliğin projede hangi çağırıcıları, giriş noktalarını ve testleri etkilediğini deterministik olarak hesaplar.

> **Durum:** Faz 6 — parse ve kanonik IR (`blastree-ast`), semantik diff (`blastree-diff`), çağrı grafiği ve risk skoru (`blastree-graph`), git okuma (`blastree-git`), terminal/JSON/Markdown/SARIF raporları (`blastree-report`), `analyze` / `diff` / `github` komutları, GitHub Action (`action.yml`) ve kişisel kullanımlık tarayıcı eklentisi (`extension/`) tamam. Action ve release, özel bir test reposunda canlı olarak denendi.
>
> Tam şartname: [docs/SPEC.tr.md](docs/SPEC.tr.md)

## Crate yapısı

| Crate | Görev |
| :--- | :--- |
| `blastree-ast` | Parse, kanonik IR, eşdeğer yazım normalizasyonu, Merkle hash |
| `blastree-diff` | Ağaç eşleme, aksiyonlar, sembol seviyesine toplama, sınıflandırma |
| `blastree-graph` | Çağrı grafiği, etki alanı (blast radius), risk skoru |
| `blastree-git` | git CLI üzerinden revizyon ve dosya okuma |
| `blastree-report` | Terminal, JSON, Markdown, SARIF ve GitHub annotation çıktıları |
| `blastree-engine` | Bellek içi dosyalardan rapora analiz akışı (CLI ve WASM ortak) |
| `blastree-cli` | `blastree` komut satırı aracı |
| `blastree-wasm` | Tarayıcı eklentisi için WebAssembly arayüzü |

## Geliştirme

Gereksinimler:

- Rust stable (sürüm `rust-toolchain.toml` ile seçilir; `rustup` yeterli)
- git
- Faz 1'den itibaren bir C derleyicisi (tree-sitter gramerleri için): Windows'ta Visual Studio C++ Build Tools, Linux'ta `gcc` veya `clang`

Komutlar:

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo run -p blastree-cli -- --version
```

Kullanım:

```sh
# Geçerli dalı main ile karşılaştır (merge-base'ten itibaren)
blastree analyze --base main
# Commit'lenmemiş değişiklikler, Markdown özet
blastree analyze --working-tree --format markdown
# SARIF ve JSON dosyaları; kırıcı API değişikliğinde çıkış kodu 1
blastree analyze --base main --out-sarif blastree.sarif --out-json blastree.json --fail-on-breaking
# İki dosyayı doğrudan karşılaştır
blastree diff old/pricing.ts new/pricing.ts
```

Ayarlar repo kökündeki `.blastree.toml` dosyasından okunur (bkz. şartname §9.3).

## GitHub Action

```yaml
name: Blastree
on:
  pull_request:
    types: [opened, synchronize, reopened]
permissions:
  contents: read
  pull-requests: write
  checks: write
jobs:
  blastree:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
        with:
          fetch-depth: 0   # merge-base için tüm geçmiş gerekir
      - uses: <owner>/blastree@v0.1.0
        with:
          fail-on-breaking: "true"
```

Action PR'a tek bir yorum yazar (sonraki push'larda aynı yorumu günceller), satır içi annotation'lı bir `Blastree` check run'ı oluşturur ve raporu job summary'ye ekler. Fork'tan gelen PR'larda token salt okunur olduğu için rapor job summary'de, bulgular adım annotation'ları olarak görünür. Girdiler ve çıktılar için bkz. [action.yml](action.yml) ve şartname §10.

## Tarayıcı eklentisi (kişisel kullanım)

`extension/` klasöründeki Chrome eklentisi, açık olan GitHub pull request'inin semantik diff'ini yan panelde gösterir. Analiz tarayıcıda, WebAssembly'ye derlenmiş aynı Rust motoruyla yapılır.

- GitHub sayfasına dokunmaz.
- Yalnızca `api.github.com`'a istek atar. İstekleri sen **Analyze**'a bastığında, tek tek ve kota sınırları içinde gönderir.
- Etki alanı (blast radius) hesaplamaz; bunun için Action kullanılır.

Kurallara uyum ayrıntıları şartnamenin §10.8 bölümünde.

Derleme (bir kez; clang/LLVM ve `cargo install wasm-bindgen-cli --version <Cargo.lock'taki sürüm>` gerekir):

```sh
rustup target add wasm32-unknown-unknown
node scripts/build-extension.mjs
```

Kurulum: Chrome'da `chrome://extensions` → **Geliştirici modu** → **Paketlenmemiş öğe yükle** → `extension` klasörü. Ardından bir PR sayfasındayken araç çubuğundaki Blastree simgesine tıklayıp **Analyze**'a bas.

Özel repolar için ayarlar sayfasına, yalnızca ilgili repolara erişen, salt okunur (*Contents* ve *Pull requests: Read-only*) ve süresi dolan bir fine-grained token girebilirsin.

Testler: `cd extension && npm test`.

## Lisans

Henüz belirlenmedi.

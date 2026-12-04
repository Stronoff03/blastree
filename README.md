# Blastree

AST tabanlı semantik diff ve etki alanı (blast radius) motoru. Pull request'leri satır satır değil, derleyicinin gördüğü sözdizimi ağacı üzerinden karşılaştırır; biçim ve taşıma gürültüsünü ayıklar, gerçek mantık değişikliklerini sınıflandırır ve her değişikliğin projede hangi çağırıcıları, giriş noktalarını ve testleri etkilediğini deterministik olarak hesaplar.

> **Durum:** Faz 5 — parse ve kanonik IR (`blastree-ast`), semantik diff (`blastree-diff`), çağrı grafiği ve risk skoru (`blastree-graph`), git okuma (`blastree-git`), terminal/JSON/Markdown/SARIF raporları (`blastree-report`), `analyze` / `diff` / `github` komutları ve GitHub Action (`action.yml`) tamam. Canlı GitHub testi ve ilk release henüz yapılmadı.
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
| `blastree-cli` | `blastree` komut satırı aracı |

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

## Lisans

Henüz belirlenmedi.

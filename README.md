# Blastree

AST tabanlı semantik diff ve etki alanı (blast radius) motoru. Pull request'leri satır satır değil, derleyicinin gördüğü sözdizimi ağacı üzerinden karşılaştırır; biçim ve taşıma gürültüsünü ayıklar, gerçek mantık değişikliklerini sınıflandırır ve her değişikliğin projede hangi çağırıcıları, giriş noktalarını ve testleri etkilediğini deterministik olarak hesaplar.

> **Durum:** Faz 3 — `blastree-ast` (parse, kanonik IR, Merkle hash, TS/TSX/JS/Python adaptörleri), `blastree-diff` (dört fazlı ağaç eşleme, sembol seviyesine toplama, değişiklik sınıflandırma, satır atfı) ve `blastree-graph` (modül çözümleme, güven etiketli çağrı grafiği, sarkan referanslar, etki alanı, risk skoru) tamam. CLI komutları henüz analiz yapmıyor.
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

## Lisans

Henüz belirlenmedi.

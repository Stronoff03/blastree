# Blastree

AST tabanlı semantik diff ve etki alanı (blast radius) motoru. Pull request'leri satır satır değil, derleyicinin gördüğü sözdizimi ağacı üzerinden karşılaştırır; biçim ve taşıma gürültüsünü ayıklar, gerçek mantık değişikliklerini sınıflandırır ve her değişikliğin projede hangi çağırıcıları, giriş noktalarını ve testleri etkilediğini deterministik olarak hesaplar.

> **Durum:** Faz 4 — `blastree-ast` (parse, kanonik IR, Merkle hash, TS/TSX/JS/Python adaptörleri), `blastree-diff` (dört fazlı ağaç eşleme, sembol seviyesine toplama, değişiklik sınıflandırma, satır atfı), `blastree-graph` (modül çözümleme, güven etiketli çağrı grafiği, sarkan referanslar, etki alanı, risk skoru), `blastree-git` (git CLI, merge-base, rename tespiti, çalışma ağacı modu), `blastree-report` (terminal, JSON, Markdown, SARIF 2.1.0) ve `blastree analyze` / `blastree diff` komutları tamam. GitHub Action modu Faz 5'te.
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

## Lisans

Henüz belirlenmedi.

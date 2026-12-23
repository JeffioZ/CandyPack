# CandyPack

English | [简体中文](https://github.com/JeffioZ/CandyPack/blob/master/README.zh-CN.md)

Ultra-compact, zero-monomorphization-bloat **TOML 1.0 + JSON (RFC 8259)** reflection serialization library for Rust.

Part of the **Candy** lightweight tooling family (alongside `CandyKit` and `CandyTick`), engineered specifically for single-file desktop utilities, CLI tools, and WebAssembly where binary size and compile speed matter.

## Highlights

- **Zero monomorphization bloat**: `#[derive(CandyPack)]` generates only a compact static metadata table (`TypeDesc` / `StructDesc` / `EnumDesc`)—one shared JSON engine and one shared TOML engine serve all your types in `O(1)` `.text` size.
- **Zero runtime dependencies & zero-`syn` derive macro**: `candypack-derive` parses tokens directly with `proc_macro` only.
- **100% safe format engines**: All `unsafe` pointer/memory logic is confined to `candypack::reflect` (`PtrConst`/`PtrMut`/`PtrUninit` + `Peek`/`Slot`), while `json`, `toml`, and `convert` enforce `#![forbid(unsafe_code)]`.
- **Dual Drop-safe deserialization**: Zero-allocation `Default` fast overwrite path + `MaybeUninit` bitmask `DropGuard` for non-`Default` structs, plus layout-independent enum bridges.
- **Cross-platform**: Pure Rust—works on Windows, macOS, Linux (`x86_64` / `aarch64`, 32/64-bit) and `wasm32-unknown-unknown`.

## Size Benchmark (`benches/size_compare`)

15 nested structs + 2 enums performing TOML + JSON round-trip (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`, `x86_64-pc-windows-msvc`):

| Binary | Release Size | Delta |
|---|---:|---:|
| `bench-serde.exe` (`serde` + `toml` + `serde_json`) | `554,496 B` (`541.5 KiB`) | baseline |
| `bench-candypack.exe` (`candypack`) | **`282,624 B` (`276.0 KiB`)** | **`-265.5 KiB` (`-49.0%`)** |

## Quick Start

```toml
[dependencies]
candypack = "1"
```

```rust
use candypack::{CandyPack, json, toml};

fn default_port() -> u16 { 8080 }

#[derive(Default, CandyPack)]
#[pack(default)]
struct Config {
    #[pack(default = "default_port")]
    port: u16,
    #[pack(skip_serializing_if = "String::is_empty")]
    token: String,
}

let cfg: Config = toml::from_str("port = 9090\n")?;
let as_toml = toml::to_string_pretty(&cfg)?;
let as_json = json::to_string_pretty(&cfg)?;
```

## License

MIT

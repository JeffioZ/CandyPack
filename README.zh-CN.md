# CandyPack

[English](README.md) | 简体中文

面向 Rust 单文件桌面工具、CLI 和 WebAssembly 的轻量级 TOML 1.0 + JSON（RFC 8259）反射序列化库。

## 核心特点

- 消除泛型单态化膨胀：`#[derive(CandyPack)]` 只生成静态元数据表，全局共享一份 JSON 引擎和一份 TOML 引擎，代码段体积不会随结构体数量线性增长。
- 零外部运行时依赖、无 `syn` 过程宏：`candypack-derive` 直接基于标准 `proc_macro` 手写解析，不引入 `syn`、`quote` 或 `proc-macro2`。
- 格式引擎全安全实现：所有 `unsafe` 收敛在 `reflect` 内核（`PtrConst` / `PtrMut` / `PtrUninit` 与 `Peek` / `Slot`），`json`、`toml`、`convert` 模块均强制 `#![forbid(unsafe_code)]`。
- 双路径 Drop 安全：`Default` 结构体在栈上直接覆写，无需额外堆分配；非 `Default` 结构体使用 `MaybeUninit` 与位图 `DropGuard`，解析半途报错时按位清理已初始化字段。
- 跨平台：纯 Rust 实现，支持 Windows、macOS、Linux（x86_64 / ARM64）以及 `wasm32-unknown-unknown`。

## 体积实测（`benches/size_compare`）

15 个嵌套结构体与 2 个枚举执行 TOML + JSON 双向读写（`opt-level = "z"`、`lto = "fat"`、`codegen-units = 1`、`panic = "abort"`、`strip = true`）：

| 产物 | Release 体积 | 差值 |
|---|---:|---:|
| `bench-serde.exe`（`serde` + `toml` + `serde_json`） | `554,496 B`（`541.5 KiB`） | 基线 |
| `bench-candypack.exe`（`candypack`） | **`282,624 B`（`276.0 KiB`）** | **`-265.5 KiB`（`-49.0%`）** |

## 许可证

MIT

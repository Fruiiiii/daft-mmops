# special_characters_filter 跨机对照测试指导（鲲鹏 950 vs x86 对标机）

本目录提供在两台机器上可完全复现的基准脚本与待填写数据表。两台机器均无法被直接访问，
请按本文步骤分别执行，把实测结果填入本文件末尾的表格（或另存一份填写后的副本），
并把原始日志一并回传。

- 内核微基准：`rust/kernels/mmops-kernel-text/src/kernel_bench.rs` 中的 ignored 测试
  `kernel_bench_microbench`（与 920B 实测使用同一套生成器、workload 和计时协议）。
- 端到端基准：`benchmarks/special_characters_filter/e2e_bench.py`
  （Arrow batch 直接调用 + 真实 Daft `select`）。
- 本文件：测试步骤、口径定义、期望校验值、空白数据表。

## 1. 对照口径

| 编号 | 对照 | 目的 | 说明 |
| --- | --- | --- | --- |
| ① | 950 `ours_neon` vs 950 `ours_scalar` | 同机主指标：隔离 NEON 流水线相对标量的收益 | 同一二进制、同一 CPU、同一编译参数，最干净 |
| ② | 950 `ours_scalar` vs x86 `ours_scalar` | 跨机标量基线：隔离 CPU / 编译器 / 内存系统差异 | 两边是同一份标量算法 |
| ③ | 950 `ours_neon` vs x86 `ours_scalar` | 最终对外参考（鲲鹏优化 vs 对标 x86 标量） | 混合了 ISA 与平台差异，仅作参考 |
| ④ | 950 `ours_neon` vs 950 `reference_style` | 对齐参考仓库 `mmops-simd::chars` 实现形态 | 仅在 aarch64 上测试 |
| ⑤ | 各机 `native` vs `fallback` | 端到端 Python / Daft 链路收益 | 同机比较为主 |

注意事项：

- 950 上生产路径走 NEON（ASIMD）；即使机器支持 SVE/SVE2，当前内核也**未**实现 SVE 路径，
  请如实记录 CPU flags 即可。
- x86 上生产路径就是标量算法（没有 x86 SIMD 实现），所以 x86 只跑 `ours_scalar`。
- 单机主指标以 ① 为准；② 只有在两台机器 Rust 工具链版本、编译参数、绑核方式一致时才具可比性。
- 不要修改基准脚本里的 workload 生成器、轮数口径或编译 profile（`lto = "thin"`、
  `codegen-units = 1` 已在 workspace profile 中固定）。如果因环境原因必须加 `RUSTFLAGS`，
  请记录并在两台机器上保持一致。

## 2. 环境与前置检查

在两台机器上分别执行，并把输出保存为 `env_$(hostname).txt`：

```bash
cd daft-mmops
git rev-parse HEAD
git status --short
rustc --version
cargo --version
python3 --version
python3 -c "import sysconfig; print('EXT_SUFFIX =', sysconfig.get_config_var('EXT_SUFFIX'))"
python3 -c "import pyarrow; print('pyarrow =', pyarrow.__version__)"
python3 -c "import daft; print('daft =', daft.__version__)"
uname -a
lscpu
lscpu | grep -i flags
cat /proc/loadavg
```

绑核要求：

- 选择一颗空闲的**物理核**，避开同核 SMT 兄弟线程；可用 `lscpu -e` 查看
  `CPU` 与 `CORE` 的对应关系，例如 `taskset -c 2`。
- 测试前避免在该机器上运行其他重负载任务，记录测试前后的 `/proc/loadavg`。
- 保持两台机器的执行方式一致：`nice -n 5 taskset -c <空闲物理核> ...`。

## 3. 正确性验证（先做，失败则停止）

### 3.1 Rust 单元测试

```bash
cargo test --release --offline --manifest-path rust/kernels/Cargo.toml -p mmops-kernel-text --lib
```

期望结果：

| 机器 | 期望输出 |
| --- | --- |
| 鲲鹏 950（aarch64） | `10 passed; 0 failed; 1 ignored` |
| x86 对标机 | `5 passed; 0 failed; 1 ignored` |

`1 ignored` 就是本次要手动运行的 `kernel_bench_microbench`。
如因本机无离线缓存导致 `--offline` 失败，可去掉 `--offline` 重试，并在备注中注明。

### 3.2 构建并验证 PyO3 扩展

方式 A（推荐，联网或本地依赖齐全时）：

```bash
python3 -m pip install -e .
```

方式 B（离线，与 920B 验证方式一致）：

```bash
cargo build --release --offline --manifest-path rust/pyo3/Cargo.toml
SUFFIX=$(python3 -c "import sysconfig; print(sysconfig.get_config_var('EXT_SUFFIX'))")
cp rust/pyo3/target/release/libmmops_pyo3.so "src/mmops/_pyo3${SUFFIX}"
```

确认扩展可导入（必须指向真实 PyO3 模块，不能报错）：

```bash
python3 -c "import mmops; print(mmops.__file__); print(mmops._pyo3)"
python3 -c "import mmops; print(mmops._pyo3.special_characters_filter_arrow)"
```

### 3.3 Python 算子测试

```bash
pytest -q tests/operators/text/test_special_characters_filter.py tests/test_pyo3.py
```

期望（扩展构建成功时）：`25 passed, 1 skipped`。

## 4. Rust 内核微基准

先预编译，避免编译过程影响测量环境：

```bash
cargo test --release --offline --manifest-path rust/kernels/Cargo.toml \
  -p mmops-kernel-text --lib --no-run
```

然后运行基准（默认 7 轮，方法间逐轮交错，取中位数；`MMOPS_BENCH_ROUNDS=7` 显式写出）：

```bash
MMOPS_BENCH_ROUNDS=7 nice -n 5 taskset -c <空闲物理核> \
  cargo test --release --offline --manifest-path rust/kernels/Cargo.toml \
  -p mmops-kernel-text --lib kernel_bench -- --ignored --nocapture \
  2>&1 | tee kernel_bench_$(hostname).log
```

建议同一台机器独立运行 **3 次**，保留 3 份日志；表格填写 3 次 `median_s` 的中位数。

脚本行为说明：

- 开始会打印 `arch=...`、`rounds=7`；950 上还会打印 `asimd=true`，x86 上会打印
  `avx2=... avx512f=... avx512bw=...`。
- 每个 workload 会打印 `bytes`、`chars`、各方法的 `median/min/MB/s/checksum`；
  950 还会打印 `speedup:` 汇总行。
- 测试内部已经断言所有方法结果一致、多轮结果确定；如果断言失败会直接 panic。
- 请核对每个 workload 的 `checksum=(specials,chars)` 与表 A 中预填的期望值完全一致。
  若不一致，停止测试并回传日志。

950 方法说明（输出中的标签）：

| 标签 | 说明 |
| --- | --- |
| `ours_neon` | 生产分派 `count_specials_and_chars`（aarch64 走 NEON 流水线） |
| `ours_scalar` | 纯标量 `count_specials_and_chars_scalar` |
| `reference_style` | 参考仓库 `mmops-simd::chars` 形态（纯 ASCII 走 ASCII loop，混合走无纯 ASCII 块快路径的混合循环） |
| `ascii_only_neon` | 仅纯 ASCII NEON 计数循环（对照纯 ASCII 快路径收益） |

x86 只有 `ours_scalar`（生产分派即标量）。

## 5. 端到端基准

确认第 3.2 节扩展已构建成功后运行：

```bash
nice -n 5 taskset -c <空闲物理核> \
  python3 benchmarks/special_characters_filter/e2e_bench.py \
  2>&1 | tee e2e_$(hostname).log
```

建议每台机器独立运行 2 次，保留全部日志；表格填写第 1 次运行（或两次的中位数，并在备注说明）。

脚本行为说明：

- 开头打印 Python / 平台 / pyarrow / `mmops.__file__` / `mmops._pyo3`，运行前后打印
  `/proc/loadavg`。
- Arrow batch 部分 6 个 workload，每个 workload 内 `native` 与 `fallback` 各跑 3 轮交错，
  输出 median 耗时、speedup、`match`（必须为 `True`）。
- 真实 Daft 部分对 `reference_gen_50k` 走 `df.select(special_characters_filter(df["text"]).alias("keep")).to_pydict()`，
  `native` 与 `fallback` 各 2 轮交错，输出 `daft_native_s`、`daft_fallback_s`、`speedup`、
  `daft match`（必须为 `True`）。
- `fallback` 是纯 Python 路径（逐行 decode + bisect），仅用于同机对照，不代表生产路径。
- 如果出现 `DAFT_BENCH_ERROR` 或 `match=False`，请把完整 traceback 回传。

## 6. 空白数据表

> 所有实测单元格留空，请直接填写；未测试可用 `N/A`。

### 表 0 环境信息

| 项目 | 鲲鹏 950 | x86 对标机 |
| --- | --- | --- |
| CPU 型号 | | |
| 架构（`uname -m`） | | |
| 物理核 / 逻辑核 | | |
| 主频 / 频率调节策略 | | |
| L1 / L2 / L3 缓存 | | |
| NUMA / 内存 | | |
| OS / 内核版本 | | |
| CPU flags（asimd/sve/sve2/avx2/avx512f/avx512bw） | | |
| rustc / cargo 版本 | | |
| Python / pyarrow / daft 版本 | | |
| git commit | | |
| 绑核（taskset CPU 编号） | | |
| 测试前 loadavg | | |
| 测试后 loadavg | | |
| 备注（RUSTFLAGS、离线缓存、其他） | | |

### 表 1 正确性验证结果

| 项目 | 鲲鹏 950 实际结果 | x86 对标机 实际结果 |
| --- | --- | --- |
| `cargo test --release ... --lib` | | |
| `pytest -q tests/operators/text/test_special_characters_filter.py tests/test_pyo3.py` | | |
| `python -c "import mmops; print(mmops._pyo3)"` | | |
| 扩展构建方式（A / B / 其他） | | |

### 表 2A 内核微基准原始耗时（鲲鹏 950）

| workload | n | MB（约） | 期望 checksum `(specials,chars)` | `ours_neon` median_s | `ours_neon` min_s | `ours_neon` MB/s | `ours_scalar` median_s | `ours_scalar` min_s | `ours_scalar` MB/s | `reference_style` median_s | `ascii_only_neon` median_s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `reference_gen_70pct_ascii_200k` | 200000 | 47.5 | `(16555128,44504192)` | | | | | | | | |
| `pure_ascii_200k` | 200000 | 49.6 | `(19826899,49569376)` | | | | | | | | |
| `mixed_cjk_100k` | 100000 | 25.6 | `(2371099,11947656)` | | | | | | | | |
| `emoji_mix_100k` | 100000 | 20.4 | `(4058041,14816558)` | | | | | | | | |
| `emoji_dense_100k` | 100000 | 9.6 | `(2258599,2723202)` | | | | | | | | |
| `short_1_15chars_500k` | 500000 | 6.4 | `(1191934,4002084)` | | | | | | | | |
| `short_ascii_1_15chars_500k` | 500000 | 4.0 | `(1798748,3997897)` | | | | | | | | |
| `long_ascii_4k_20k` | 20000 | 81.9 | `(32769995,81920000)` | | | | | | | | |
| `long_mixed_4k_20k` | 20000 | 177.0 | `(16255715,81920000)` | | | | | | | | |

### 表 2B 内核微基准原始耗时（x86 对标机）

| workload | n | MB（约） | 期望 checksum `(specials,chars)` | `ours_scalar` median_s | `ours_scalar` min_s | `ours_scalar` MB/s |
| --- | --- | --- | --- | --- | --- | --- |
| `reference_gen_70pct_ascii_200k` | 200000 | 47.5 | `(16555128,44504192)` | | | |
| `pure_ascii_200k` | 200000 | 49.6 | `(19826899,49569376)` | | | |
| `mixed_cjk_100k` | 100000 | 25.6 | `(2371099,11947656)` | | | |
| `emoji_mix_100k` | 100000 | 20.4 | `(4058041,14816558)` | | | |
| `emoji_dense_100k` | 100000 | 9.6 | `(2258599,2723202)` | | | |
| `short_1_15chars_500k` | 500000 | 6.4 | `(1191934,4002084)` | | | |
| `short_ascii_1_15chars_500k` | 500000 | 4.0 | `(1798748,3997897)` | | | |
| `long_ascii_4k_20k` | 20000 | 81.9 | `(32769995,81920000)` | | | |
| `long_mixed_4k_20k` | 20000 | 177.0 | `(16255715,81920000)` | | | |

### 表 3 派生加速比（由表 2A / 2B 中位数计算）

| workload | 950 `ours_neon`/`ours_scalar` | 950 `ours_neon`/`reference_style` | 950 `ours_scalar`/`reference_style` | 950 `ascii_only_neon`/`ours_scalar` | 跨机 950 `ours_scalar` ÷ x86 `ours_scalar` | 跨机 950 `ours_neon` ÷ x86 `ours_scalar` |
| --- | --- | --- | --- | --- | --- | --- |
| `reference_gen_70pct_ascii_200k` | | | | | | |
| `pure_ascii_200k` | | | | | | |
| `mixed_cjk_100k` | | | | | | |
| `emoji_mix_100k` | | | | | | |
| `emoji_dense_100k` | | | | | | |
| `short_1_15chars_500k` | | | | | | |
| `short_ascii_1_15chars_500k` | | | | | | |
| `long_ascii_4k_20k` | | | | | | |
| `long_mixed_4k_20k` | | | | | | |

### 表 4A 端到端结果（鲲鹏 950）

| workload | MB | `native_s` | `fallback_s` | speedup | match |
| --- | --- | --- | --- | --- | --- |
| `reference_gen_50k` | | | | | |
| `pure_ascii_50k` | | | | | |
| `mixed_cjk_50k` | | | | | |
| `emoji_mix_50k` | | | | | |
| `long_ascii_2k` | | | | | |
| `long_mixed_2k` | | | | | |
| Daft select `reference_gen_50k` | — | | | | |

### 表 4B 端到端结果（x86 对标机）

| workload | MB | `native_s` | `fallback_s` | speedup | match |
| --- | --- | --- | --- | --- | --- |
| `reference_gen_50k` | | | | | |
| `pure_ascii_50k` | | | | | |
| `mixed_cjk_50k` | | | | | |
| `emoji_mix_50k` | | | | | |
| `long_ascii_2k` | | | | | |
| `long_mixed_2k` | | | | | |
| Daft select `reference_gen_50k` | — | | | | |

### 表 5 异常与备注

| 机器 | 现象 / 备注 |
| --- | --- |
| 鲲鹏 950 | |
| x86 对标机 | |

## 7. 回传清单

1. 填写后的本文件（或包含表 0–表 5 的独立文件，格式不限）。
2. 两台机器的 `env_$(hostname).txt`。
3. 两台机器各 3 份 `kernel_bench_$(hostname).log`（含完整 stdout）。
4. 两台机器各次 `e2e_$(hostname).log`。

## 8. 已知限制与解读提醒

- 跨机比较受 CPU 主频、缓存、内存带宽、NUMA、虚拟化、编译器版本与代码生成影响，
  必须结合表 0 一起解读；同机 ① 才是 NEON 优化本身的净收益。
- 微基准按字符串逐个调用内核，不含 Arrow/Daft 的批处理与调度开销；端到端结果包含
  Daft 执行、`to_pydict()` 转换等固定成本，绝对耗时不能当作纯内核耗时。
- `emoji_dense_100k` 是用于暴露 NEON 稀疏路径负收益的对抗性边界负载，属于预期观察项，
  不是功能缺陷。
- 短串（`short_*`）在 aarch64 上按设计走标量路径，950 的 `ours_neon` 与 `ours_scalar`
  接近或相同属正常现象。
- Daft 异步执行不保证全局行序；本基准比较的是同一输入下 native / fallback 的输出是否一致。
